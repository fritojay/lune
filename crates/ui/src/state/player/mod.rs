//! The player: transport, volume, and what the UI and the OS show as playing.
//! The queue is the [`QueueManager`]'s: this asks it for each edit and passes
//! it the engine's events.

mod opening;
mod queue;
mod volume;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lune_core::{
    Catalog, MAX_VOLUME_PERCENT, Queue, Repeat, Settings, SlotId, TrackRef, WindowState,
    gain_source,
};
use lune_engine::{
    Event, OutputKind, PlayId, PlaybackState, Player as Engine, PlayerConfig, QueueEntry, Upcoming,
};

use self::opening::{Finished, Opening, Resume, resume_from};
use self::queue::{QueueManager, QueuePlayer};
use self::volume::Volume;
use crate::platform::media_controls::{self, MediaCommand, MediaControls, NowPlaying, Playback};
use crate::services::changes::Change;
use crate::services::ui_thread::{AnyUiThread, UiThread};
use crate::services::{Services, format, ticker};

pub struct Player {
    services: Services,
    shown: Shown,
    queue: QueueManager,
    /// The library the queued tracks are in, once it has loaded.
    catalog: Option<Rc<Catalog>>,
    /// Tracks whose playback started, until [`Self::take_played`].
    played: Vec<i64>,
    /// The device chosen in the settings, or `None` for the default.
    output_device: Option<String>,
    gapless: bool,
    player: Option<Arc<Engine>>,
    closing: Vec<JoinHandle<()>>,
    opening: Opening,
    cover_id: Option<i64>,
    /// Media keys and the OS Now Playing display.
    media: Option<Box<dyn MediaControls>>,
    /// What the OS was last told, to send only changes.
    media_now: NowPlaying,
    media_state: Option<PlaybackState>,
    /// Polled more often while playing, so the position moves smoothly.
    poll_fast: Arc<AtomicBool>,
    /// Set by `start`.
    ui: Option<AnyUiThread<Player>>,
}

/// Everything the UI shows of a [`Player`], to redraw only once it changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    available: bool,
    playing: bool,
    has_track: bool,
    position: f64,
    duration: f64,
    title: String,
    artist: String,
    album: String,
    cover: Option<PathBuf>,
    current_track_id: Option<i64>,
    queue_index: Option<usize>,
    shuffle: bool,
    repeat: Repeat,
    volume: f64,
    muted: bool,
}

impl Shown {
    /// What to say changed from this to `now`, if anything.
    pub fn change_to(&self, now: &Self) -> Option<Change> {
        if self == now {
            return None;
        }
        let moved = Self {
            position: now.position,
            ..self.clone()
        };
        Some(if moved == *now {
            Change::Position
        } else {
            Change::Playback
        })
    }
}

impl Player {
    /// An empty queue at the volume of `window`, which plays as `settings`
    /// say once [`Self::start`] has opened the output.
    pub fn new(window: &WindowState, settings: &Settings, services: Services) -> Self {
        let saves = services.saves.clone();
        let queue = QueueManager::new(move |save| saves.save(save), services.changes.clone());
        queue.set_gain_source(gain_source(settings));
        Self {
            services,
            queue,
            catalog: None,
            played: Vec::new(),
            output_device: settings.output_device.clone(),
            gapless: settings.gapless,
            shown: Shown {
                volume: f64::from(window.volume_percent) / f64::from(MAX_VOLUME_PERCENT),
                muted: window.muted,
                ..Shown::default()
            },
            player: None,
            closing: Vec::new(),
            opening: Opening::default(),
            cover_id: None,
            media: None,
            media_now: NowPlaying::default(),
            media_state: None,
            poll_fast: Arc::default(),
            ui: None,
        }
    }

    /// If it can't close in the background, it closes here.
    fn close(&mut self, player: impl Send + 'static) {
        self.closing.extend(close(player));
    }
}

impl Drop for Player {
    /// The app is quitting: it doesn't wait for the output to close.
    fn drop(&mut self) {
        if let Some(player) = self.player.take() {
            self.queue.disconnect();
            drop(close(player));
        }
    }
}

/// Drops `player` on its own thread, never on the UI thread: dropping one
/// waits for its output thread, which waits for the sound server, and that
/// may have stopped answering.
fn close(player: impl Send + 'static) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("lune-output-close".into())
        .spawn(move || drop(player))
        .inspect_err(
            |err| tracing::warn!(%err, "could not close the audio output in the background"),
        )
        .ok()
}

impl Player {
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// The queue as it is now.
    pub fn queue(&self) -> Rc<Queue> {
        self.queue.get()
    }

    /// Saves where playback has got to, before quitting.
    pub fn save_position(&self) {
        self.queue.save_position();
    }

    pub fn available(&self) -> bool {
        self.shown.available
    }

    pub fn playing(&self) -> bool {
        self.shown.playing
    }

    pub fn has_track(&self) -> bool {
        self.shown.has_track
    }

    /// In seconds.
    pub fn position(&self) -> f64 {
        self.shown.position
    }

    /// In seconds.
    pub fn duration(&self) -> f64 {
        self.shown.duration
    }

    pub fn title(&self) -> &str {
        &self.shown.title
    }

    pub fn artist(&self) -> &str {
        &self.shown.artist
    }

    pub fn album(&self) -> &str {
        &self.shown.album
    }

    /// The cover's thumbnail, once it is made.
    pub fn cover(&self) -> Option<&Path> {
        self.shown.cover.as_deref()
    }

    pub fn current_track_id(&self) -> Option<i64> {
        self.shown.current_track_id
    }

    pub fn queue_index(&self) -> Option<usize> {
        self.shown.queue_index
    }

    pub fn shuffle(&self) -> bool {
        self.shown.shuffle
    }

    pub fn repeat(&self) -> Repeat {
        self.shown.repeat
    }

    /// From 0 to 1.
    pub fn volume(&self) -> f64 {
        self.shown.volume
    }

    pub fn muted(&self) -> bool {
        self.shown.muted
    }

    /// Opens the audio output and starts following playback.
    pub fn start(&mut self, ui: impl UiThread<Self>) {
        let ui = AnyUiThread::new(ui);
        self.ui = Some(ui.clone());
        self.open_output(None);
        let fast = Arc::clone(&self.poll_fast);
        let interval = move || {
            if fast.load(Ordering::Relaxed) {
                POLL_PLAYING
            } else {
                POLL_STOPPED
            }
        };
        // Also reconnects a lost output, so it runs while stopped too.
        if let Err(err) = ticker::every(ui.clone(), interval, Self::poll) {
            self.services
                .errors
                .report(&format!("Playback can't be followed: {err}"));
        }
        // Created on the UI (main) thread, as macOS requires.
        let media = media_controls::system(move |command| {
            ui.invoke(move |player| player.media_command(command));
        });
        self.media = media;
        let output = self.volume_state().output();
        if let Some(media) = &mut self.media {
            media.set_volume(output);
            media.set_shuffle(self.shown.shuffle);
            media.set_repeat(self.shown.repeat);
        }
    }

    /// Starts with the saved queue. The catalog comes next, with
    /// [`Self::set_catalog`].
    pub fn load_queue(&mut self, queue: Queue) {
        self.queue.load(queue);
    }

    /// Shows the queued tracks as `catalog` has them.
    pub fn set_catalog(&mut self, catalog: Rc<Catalog>) {
        self.catalog = Some(Rc::clone(&catalog));
        self.show_queue();
        // A rescan may have read new ReplayGain tags for queued tracks.
        self.queue
            .refresh_gains(|id| catalog.by_id(id).map(|track| track.replaygain));
    }

    /// Takes the settings that changed `before` them into effect.
    pub fn apply_settings(&mut self, before: &Settings, settings: &Settings) {
        self.gapless = settings.gapless;
        if before.gapless != settings.gapless
            && let Some(player) = &self.player
        {
            log_err(player.set_gapless(self.gapless));
        }
        let gain = |s: &Settings| {
            (
                s.replaygain,
                s.replaygain_preamp_db,
                s.replaygain_untagged_db,
            )
        };
        if gain(before) != gain(settings) {
            self.queue.set_gain_source(gain_source(settings));
        }
        if before.output_device != settings.output_device {
            self.output_device.clone_from(&settings.output_device);
            self.reopen();
        }
    }

    /// The tracks whose playback started since the last call.
    pub fn take_played(&mut self) -> Vec<i64> {
        std::mem::take(&mut self.played)
    }

    /// Replaces the queue with `tracks` and plays from `start`.
    pub fn play_tracks(&mut self, tracks: Vec<TrackRef>, start: usize) {
        self.forget_resume();
        self.queue.play_tracks(tracks, start);
        self.show_queue();
    }

    pub fn play_queue_row(&mut self, row: usize) {
        self.forget_resume();
        self.queue.play_row(row);
        self.show_queue();
    }

    /// Inserts `tracks` after the current one.
    pub fn play_next(&mut self, tracks: Vec<TrackRef>) {
        self.queue.play_next(tracks);
        self.show_queue();
    }

    pub fn add_to_queue(&mut self, tracks: Vec<TrackRef>) {
        self.queue.add(tracks);
        self.show_queue();
    }

    /// Inserts `tracks` before the queue's row now at `to`.
    pub fn insert_in_queue(&mut self, tracks: Vec<TrackRef>, to: usize) {
        self.queue.insert(tracks, to);
        self.show_queue();
    }

    /// Takes out tracks deleted from the library. A playing one plays on, and
    /// the one that took its place follows, as when the user removes it.
    pub fn forget_tracks(&mut self, deleted: &HashSet<i64>) {
        self.queue.forget_tracks(deleted);
        self.show_queue();
    }

    pub fn remove_queue_rows(&mut self, rows: &[usize]) {
        self.queue.remove_rows(rows);
        self.show_queue();
    }

    /// Moves the queue's `rows`, keeping their order, to before the row now
    /// at `to`.
    pub fn move_queue_rows(&mut self, rows: &[usize], to: usize) {
        self.queue.move_rows(rows, to);
        self.show_queue();
    }

    pub fn clear_queue(&mut self) {
        self.forget_resume();
        self.queue.clear();
        self.show_queue();
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.queue.set_shuffle(on);
        self.show_queue();
    }

    /// Off, then all, then one.
    pub fn cycle_repeat(&mut self) {
        self.set_repeat(self.queue.get().repeat().next());
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.queue.set_repeat(repeat);
        self.show_queue();
    }

    pub fn toggle_pause(&mut self) {
        let Some(player) = &self.player else {
            if let Some((_, position, playing)) = self.opening.toggle_resume() {
                self.shown.playing = playing;
                let state = if playing {
                    PlaybackState::Playing
                } else {
                    PlaybackState::Paused
                };
                self.report_playback(state, position);
            }
            return;
        };
        if player.status().state != PlaybackState::Stopped {
            player.toggle_pause();
            return;
        }
        self.queue.play();
        self.show_queue();
    }

    pub fn next(&mut self) {
        self.queue.next();
        self.show_queue();
    }

    /// Restarts the current track if more than a few seconds have played,
    /// otherwise goes to the previous one.
    pub fn previous(&mut self) {
        let Some(player) = &self.player else {
            return;
        };
        let status = player.status();
        let current = self.queue.get().current_slot();
        // Else the current one was only just asked for.
        let heard = status.entry.map(|entry| SlotId(entry.0)) == current;
        if heard && status.position > PREVIOUS_RESTART_AFTER {
            log_err(player.seek(Duration::ZERO));
            return;
        }
        self.queue.previous();
        self.show_queue();
    }

    pub fn seek(&mut self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let target = Duration::from_secs_f64(seconds.max(0.0));
        let Some(player) = &self.player else {
            self.opening.seek_resume(target);
            return;
        };
        log_err(player.seek(target));
        // Tell the OS now: the engine reports the new position a moment later.
        let state = player.status().state;
        self.report_playback(state, target);
    }

    /// Seeks `seconds` (negative for back) from the position.
    pub fn seek_by(&mut self, seconds: f64) {
        let target = (self.shown.position + seconds).clamp(0.0, self.shown.duration.max(0.0));
        self.seek(target);
    }

    /// `volume` is 0 to 1, the slider's position.
    pub fn set_volume(&mut self, volume: f64) {
        let mut state = self.volume_state();
        state.set_level(volume);
        self.apply_volume(state);
    }

    pub fn toggle_mute(&mut self) {
        let mut state = self.volume_state();
        state.toggle_mute();
        self.apply_volume(state);
    }

    fn volume_state(&self) -> Volume {
        Volume {
            level: self.shown.volume,
            muted: self.shown.muted,
        }
    }

    fn apply_volume(&mut self, state: Volume) {
        self.shown.volume = state.level;
        self.shown.muted = state.muted;
        let output = state.output();
        if let Some(player) = &self.player {
            player.set_volume(output as f32);
        }
        if let Some(media) = &mut self.media {
            media.set_volume(output);
        }
    }

    fn media_command(&mut self, command: MediaCommand) {
        let state = match &self.player {
            Some(player) => Some(player.status().state),
            None => self.opening.resumes_playing().map(|playing| {
                if playing {
                    PlaybackState::Playing
                } else {
                    PlaybackState::Paused
                }
            }),
        };
        match command {
            MediaCommand::Play if state == Some(PlaybackState::Playing) => {}
            MediaCommand::Pause if state != Some(PlaybackState::Playing) => {}
            MediaCommand::Play | MediaCommand::Pause | MediaCommand::Toggle => self.toggle_pause(),
            MediaCommand::Next => self.next(),
            MediaCommand::Previous => self.previous(),
            MediaCommand::Stop => {
                self.forget_resume();
                self.queue.stop();
            }
            // MPRIS: a position past the end of the track is ignored.
            MediaCommand::Seek(position) if position.as_secs_f64() > self.shown.duration => {}
            MediaCommand::Seek(position) => self.seek(position.as_secs_f64()),
            MediaCommand::SeekBy(seconds) => self.seek_by(seconds),
            MediaCommand::SetVolume(volume) => self.set_volume(volume),
            MediaCommand::SetShuffle(on) => self.set_shuffle(on),
            MediaCommand::SetRepeat(repeat) => self.set_repeat(repeat),
        }
    }

    /// `seconds` as the time beside the seek bar.
    pub fn clock(&self, seconds: f64) -> String {
        format::clock(seconds)
    }

    fn report_playback(&mut self, state: PlaybackState, position: Duration) {
        self.media_state = Some(state);
        if let Some(media) = &mut self.media {
            media.set_playback(match state {
                PlaybackState::Stopped => Playback::Stopped,
                PlaybackState::Paused => Playback::Paused(position),
                PlaybackState::Playing => Playback::Playing(position),
            });
        }
    }

    fn poll(&mut self) {
        let status = self.player.as_ref().map(|player| player.status());
        if self.opening.due(status.as_ref(), Instant::now()) {
            self.reopen();
            return;
        }
        let Some(status) = status else {
            return;
        };
        let playing = status.state == PlaybackState::Playing;
        self.shown.playing = playing;
        self.poll_fast.store(playing, Ordering::Relaxed);
        let position = match status.entry {
            Some(entry) => {
                self.queue.set_position(SlotId(entry.0), status.position);
                status.position
            }
            None => self.queue.get().resume_position(),
        };
        self.shown.position = position.as_secs_f64();
        if let Some(duration) = status.duration {
            self.shown.duration = duration.as_secs_f64();
        }
        // Only state changes: the OS extrapolates the position while playing.
        if self.media_state != Some(status.state) {
            self.report_playback(status.state, status.position);
        }
    }

    fn engine_event(&mut self, event: Event) {
        self.played.extend(self.queue.on_event(event));
        match event {
            Event::Started { .. } | Event::Ended { .. } => self.show_queue(),
            Event::NeedsMore { .. } => {}
        }
    }

    /// Opens the output the settings choose, or the default in its place,
    /// on another thread: finding devices can take a while. The new one goes
    /// on from `resume`, or from where an earlier failed open would have.
    fn open_output(&mut self, resume: Option<Resume>) {
        let (preferred, gapless) = (self.output_device.clone(), self.gapless);
        if !self
            .opening
            .start(preferred.as_deref(), resume, Instant::now())
        {
            return;
        }
        let config = PlayerConfig {
            output: OutputKind::Device { preferred },
            gapless,
            ..PlayerConfig::default()
        };
        let closing = std::mem::take(&mut self.closing);
        let Some(ui) = self.ui.clone() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("lune-output-open".into())
            .spawn(move || {
                // Some devices take one stream at a time, so the old ones go
                // first.
                for handle in closing {
                    let _ = handle.join();
                }
                let events = ui.clone();
                let opened = Engine::new(config, move |event| {
                    events.invoke(move |player| player.engine_event(event));
                });
                // An error means the object is gone (the app is quitting).
                ui.invoke(move |player| player.opened(opened));
            });
        if let Err(err) = spawned {
            self.opened(Err(err.into()));
        }
    }

    fn opened(&mut self, opened: lune_engine::Result<Engine>) {
        match self.opening.finish(opened) {
            Finished::Again(opened) => {
                if let Some(player) = opened {
                    self.close(player);
                }
                self.open_output(None);
            }
            Finished::Opened(player, resume) => {
                player.set_volume(self.volume_state().output() as f32);
                // It may have been toggled while the output opened.
                log_err(player.set_gapless(self.gapless));
                let player = Arc::new(player);
                self.queue.connect(player.clone());
                self.player = Some(player);
                self.shown.available = true;
                if let Some((entry, position, playing)) = resume {
                    self.queue.go_on_from(SlotId(entry.0), position, playing);
                    self.show_queue();
                }
            }
            Finished::Failed(err, first) => {
                if first {
                    self.services.errors.report(&format!(
                        "No sound output could be opened, so playback waits for one: {err}"
                    ));
                }
                self.shown.available = false;
            }
        }
    }

    /// Replaces the output, after it failed or to switch devices, and goes
    /// on from the same place in the same track.
    fn reopen(&mut self) {
        let resume = self
            .player
            .as_ref()
            .and_then(|player| resume_from(&player.status()));
        if let Some(player) = self.player.take() {
            self.queue.disconnect();
            self.close(player);
        }
        self.shown.available = false;
        self.open_output(resume);
    }

    fn forget_resume(&mut self) {
        if self.opening.forget_resume() {
            self.shown.playing = false;
            self.report_playback(PlaybackState::Stopped, Duration::ZERO);
        }
    }

    /// Shows the queue's modes and its current track.
    fn show_queue(&mut self) {
        self.show_modes();
        self.update_now_playing();
    }

    fn show_modes(&mut self) {
        let (shuffle, repeat) = {
            let queue = self.queue.get();
            (queue.shuffle(), queue.repeat())
        };
        if let Some(media) = &mut self.media {
            if shuffle != self.shown.shuffle {
                media.set_shuffle(shuffle);
            }
            if repeat != self.shown.repeat {
                media.set_repeat(repeat);
            }
        }
        self.shown.shuffle = shuffle;
        self.shown.repeat = repeat;
    }

    /// Shows the queue's current track, whether or not it is playing.
    fn update_now_playing(&mut self) {
        let (track_id, queue_index) = {
            let queue = self.queue.get();
            (
                queue.current().map(|item| item.track_id),
                queue.current_index(),
            )
        };
        let track = track_id.and_then(|id| Some(self.catalog.as_ref()?.by_id(id)?.clone()));
        if (queue_index, track_id) != (self.shown.queue_index, self.shown.current_track_id) {
            self.services.changes.add(Change::NowPlaying);
        }
        self.shown.queue_index = queue_index;
        self.shown.current_track_id = track_id;
        self.shown.has_track = track.is_some();
        let (title, artist, album) = match &track {
            Some(t) => (
                t.title.clone(),
                format::artist(t.artist.as_deref().unwrap_or_default()),
                format::album(&t.album),
            ),
            None => Default::default(),
        };
        self.shown.title = title;
        self.shown.artist = artist;
        self.shown.album = album;
        if let Some(t) = &track {
            self.shown.duration = t.duration_ms as f64 / 1000.0;
        }
        let cover_id = track.and_then(|t| t.art_id);
        self.cover_id = cover_id;
        self.show_cover();
    }

    /// Cover `art_id` was made.
    pub fn cover_ready(&mut self, art_id: i64) {
        if self.cover_id == Some(art_id) {
            self.show_cover();
        }
    }

    fn show_cover(&mut self) {
        let path = self.cover_id.and_then(|id| self.services.covers.path(id));
        self.shown.cover.clone_from(&path);
        let now = NowPlaying {
            title: self.shown.title.clone(),
            artist: self.shown.artist.clone(),
            album: self.shown.album.clone(),
            duration: self
                .shown
                .has_track
                .then(|| Duration::from_secs_f64(self.shown.duration.max(0.0))),
            cover: path,
        };
        if now != self.media_now {
            if let Some(media) = &mut self.media {
                media.set_now_playing(&now);
            }
            self.media_now = now;
        }
    }
}

const PREVIOUS_RESTART_AFTER: Duration = Duration::from_secs(3);
const POLL_PLAYING: Duration = Duration::from_millis(100);
const POLL_STOPPED: Duration = Duration::from_millis(250);

impl QueuePlayer for Engine {
    fn play(&self, play: PlayId, entry: QueueEntry, position: Duration, upcoming: Upcoming) {
        log_err(Self::play(self, play, entry, position, upcoming));
    }

    fn skip_to(&self, play: PlayId, entry: QueueEntry, upcoming: Upcoming) {
        log_err(Self::skip_to(self, play, entry, upcoming));
    }

    fn previous(&self, play: PlayId, entries: Vec<QueueEntry>) {
        log_err(Self::previous(self, play, entries));
    }

    fn stop(&self, play: PlayId) {
        log_err(Self::stop(self, play));
    }

    fn set_upcoming(&self, upcoming: Upcoming) {
        log_err(Self::set_upcoming(self, upcoming));
    }
}

fn log_err(result: lune_engine::Result<()>) {
    if let Err(err) = result {
        tracing::error!(%err, "playback command failed");
    }
}

#[cfg(test)]
#[path = "../../tests/state/player/mod_test.rs"]
mod tests;
