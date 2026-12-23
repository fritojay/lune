//! The player: transport, volume, and what the UI and the OS show as playing.
//! The queue is the [`QueueManager`](session::QueueManager)'s: this asks it
//! for each edit and passes it the engine's events.

mod opening;
mod volume;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lune_core::{ListId, Repeat, SlotId, TrackRef, gain_source};
use lune_engine::{
    Event, OutputKind, PlayId, PlaybackState, Player as Engine, PlayerConfig, QueueEntry, Upcoming,
};

use self::opening::{Finished, Opening, Resume, resume_from};
use self::volume::Volume;
use crate::platform::media_controls::{self, MediaCommand, MediaControls, NowPlaying, Playback};
use crate::services::covers;
use crate::services::format;
use crate::services::selection::{Selection, TrackSource, selected_tracks};
use crate::services::session::{self, Change, QueueManager, QueuePlayer};
use crate::services::settings::with_store;
use crate::services::ticker;
use crate::services::ui_thread::{AnyUiThread, UiThread};

pub struct Player {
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
    /// Set by `init`.
    ui: Option<AnyUiThread<Player>>,
}

/// Everything the UI shows of a [`Player`], to redraw only once it changes.
#[derive(Debug, Clone, PartialEq)]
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

impl Default for Player {
    fn default() -> Self {
        let (volume, muted) = session::volume();
        Self {
            available: false,
            playing: false,
            has_track: false,
            position: 0.0,
            duration: 0.0,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            cover: None,
            current_track_id: None,
            queue_index: None,
            shuffle: false,
            repeat: Repeat::Off,
            volume,
            muted,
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
}

impl Player {
    /// If it can't close in the background, it closes here.
    fn close(&mut self, player: impl Send + 'static) {
        self.closing.extend(close(player));
    }
}

impl Drop for Player {
    /// The app is quitting: it doesn't wait for the output to close.
    fn drop(&mut self) {
        if let Some(player) = self.player.take() {
            session::queue().disconnect();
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
    pub fn shown(&self) -> Shown {
        Shown {
            available: self.available,
            playing: self.playing,
            has_track: self.has_track,
            position: self.position,
            duration: self.duration,
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            cover: self.cover.clone(),
            current_track_id: self.current_track_id,
            queue_index: self.queue_index,
            shuffle: self.shuffle,
            repeat: self.repeat,
            volume: self.volume,
            muted: self.muted,
        }
    }

    pub fn available(&self) -> bool {
        self.available
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn has_track(&self) -> bool {
        self.has_track
    }

    /// In seconds.
    pub fn position(&self) -> f64 {
        self.position
    }

    /// In seconds.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn artist(&self) -> &str {
        &self.artist
    }

    pub fn album(&self) -> &str {
        &self.album
    }

    /// The cover's thumbnail, once it is made.
    pub fn cover(&self) -> Option<&Path> {
        self.cover.as_deref()
    }

    pub fn current_track_id(&self) -> Option<i64> {
        self.current_track_id
    }

    pub fn queue_index(&self) -> Option<usize> {
        self.queue_index
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    /// From 0 to 1.
    pub fn volume(&self) -> f64 {
        self.volume
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Opens the audio output and starts following playback.
    pub fn init(&mut self, ui: impl UiThread<Self>) {
        let ui = AnyUiThread::new(ui);
        self.ui = Some(ui.clone());
        apply_gain_source();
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
            session::report_error(&format!("Playback can't be followed: {err}"));
        }
        covers::on_ready(ui.clone(), Self::cover_ready).detach();
        // Created on the UI (main) thread, as macOS requires.
        let commands = ui.clone();
        let media = media_controls::system(move |command| {
            commands.invoke(move |player| player.media_command(command));
        });
        self.media = media;
        let output = self.volume_state().output();
        if let Some(media) = &mut self.media {
            media.set_volume(output);
            media.set_shuffle(self.shuffle);
            media.set_repeat(self.repeat);
        }
        session::on_change(ui.clone(), Change::Catalog, Self::refresh).detach();
        // Also edited from outside, when tracks are deleted from the library.
        session::on_change(ui.clone(), Change::Queue, Self::show_queue).detach();
        session::on_change(ui.clone(), Change::OutputDevice, Self::reopen).detach();
        session::on_change(ui.clone(), Change::Gapless, |controller| {
            if let Some(player) = &controller.player {
                apply_gapless(player);
            }
        })
        .detach();
        session::on_change(ui.clone(), Change::ReplayGain, |_| apply_gain_source()).detach();
    }

    // `rows` are some of `source`'s rows, in any order.

    /// From the main pane, replaces the queue with the whole view and plays
    /// from `row`; from the queue, plays its `row`.
    pub fn play(&mut self, source: TrackSource, row: usize) {
        match source {
            TrackSource::View => self.play_view(row),
            TrackSource::Queue => self.play_queue_row(row),
        }
    }

    /// Inserts the rows' tracks after the current track.
    pub fn play_next(&mut self, source: TrackSource, rows: &[usize]) {
        self.insert(source, rows, QueueManager::play_next);
    }

    pub fn add_to_queue(&mut self, source: TrackSource, rows: &[usize]) {
        self.insert(source, rows, QueueManager::add);
    }

    pub fn add_to_playlist(&mut self, source: TrackSource, rows: &[usize], playlist: ListId) {
        let track_ids = self.track_ids(source, rows);
        if !track_ids.is_empty() {
            session::edit_playlists(|playlists| {
                if let Some(playlist) = playlists.iter_mut().find(|p| p.id == playlist) {
                    playlist.track_ids.extend(track_ids);
                }
            });
        }
    }

    /// The rows' track ids, in list order.
    pub fn track_ids(&self, source: TrackSource, rows: &[usize]) -> Vec<i64> {
        selected_tracks(&Selection::new(source, rows.iter().copied()))
            .unwrap_or_default()
            .into_iter()
            .map(|track| track.id)
            .collect()
    }

    /// The track at `row`, unless it isn't in the library.
    pub fn track_id(&self, source: TrackSource, row: usize) -> Option<i64> {
        let catalog = session::catalog();
        self.track_ids(source, &[row])
            .first()
            .copied()
            .filter(|&id| catalog.is_some_and(|c| c.by_id(id).is_some()))
    }

    pub fn remove_queue_rows(&mut self, rows: &[usize]) {
        session::queue().remove_rows(rows);
        self.show_queue();
    }

    /// Moves the queue's `rows`, keeping their order, to before the row now
    /// at `to`.
    pub fn move_queue_rows(&mut self, rows: &[usize], to: usize) {
        session::queue().move_rows(rows, to);
        self.show_queue();
    }

    fn play_view(&mut self, start: usize) {
        let every_row = (0..session::view().len()).collect();
        let Some(tracks) = selected_tracks(&Selection::View(every_row)) else {
            return;
        };
        self.forget_resume();
        session::queue().play_tracks(tracks, start);
        self.show_queue();
    }

    fn play_queue_row(&mut self, row: usize) {
        self.forget_resume();
        session::queue().play_row(row);
        self.show_queue();
    }

    fn insert(
        &mut self,
        source: TrackSource,
        rows: &[usize],
        insert: fn(&QueueManager, Vec<TrackRef>),
    ) {
        let Some(tracks) = selected_tracks(&Selection::new(source, rows.iter().copied())) else {
            return;
        };
        insert(&session::queue(), tracks);
        self.show_queue();
    }

    pub fn clear_queue(&mut self) {
        self.forget_resume();
        session::queue().clear();
        self.show_queue();
    }

    pub fn set_shuffle(&mut self, on: bool) {
        session::queue().set_shuffle(on);
        self.show_queue();
    }

    /// Off, then all, then one.
    pub fn cycle_repeat(&mut self) {
        self.set_repeat(session::queue().get().repeat().next());
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        session::queue().set_repeat(repeat);
        self.show_queue();
    }

    pub fn toggle_pause(&mut self) {
        let Some(player) = &self.player else {
            if let Some(playing) = self.opening.toggle_resume() {
                self.playing = playing;
            }
            return;
        };
        if player.status().state != PlaybackState::Stopped {
            player.toggle_pause();
            return;
        }
        session::queue().play();
        self.show_queue();
    }

    pub fn next(&mut self) {
        session::queue().next();
        self.show_queue();
    }

    /// Restarts the current track if more than a few seconds have played,
    /// otherwise goes to the previous one.
    pub fn previous(&mut self) {
        let Some(player) = &self.player else {
            return;
        };
        let status = player.status();
        let current = session::queue().get().current_slot();
        // Else the current one was only just asked for.
        let heard = status.entry.map(|entry| SlotId(entry.0)) == current;
        if heard && status.position > PREVIOUS_RESTART_AFTER {
            log_err(player.seek(Duration::ZERO));
            return;
        }
        session::queue().previous();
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
        let target = (self.position + seconds).clamp(0.0, self.duration.max(0.0));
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
            level: self.volume,
            muted: self.muted,
        }
    }

    fn apply_volume(&mut self, state: Volume) {
        self.volume = state.level;
        self.muted = state.muted;
        session::set_volume(state.level, state.muted);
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
                session::queue().stop();
            }
            // MPRIS: a position past the end of the track is ignored.
            MediaCommand::Seek(position) if position.as_secs_f64() > self.duration => {}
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
        self.playing = playing;
        self.poll_fast.store(playing, Ordering::Relaxed);
        let position = match status.entry {
            Some(entry) => {
                session::queue().set_position(SlotId(entry.0), status.position);
                status.position
            }
            None => session::queue().get().resume_position(),
        };
        self.position = position.as_secs_f64();
        if let Some(duration) = status.duration {
            self.duration = duration.as_secs_f64();
        }
        // Only state changes: the OS extrapolates the position while playing.
        if self.media_state != Some(status.state) {
            self.report_playback(status.state, status.position);
        }
    }

    fn engine_event(&mut self, event: Event) {
        session::queue().on_event(event);
        match event {
            Event::Started { .. } | Event::Ended { .. } => self.show_queue(),
            Event::NeedsMore { .. } => {}
        }
    }

    /// Opens the output the settings choose, or the default in its place,
    /// on another thread: finding devices can take a while. The new one goes
    /// on from `resume`, or from where an earlier failed open would have.
    fn open_output(&mut self, resume: Option<Resume>) {
        let (preferred, gapless) = with_store(|store| {
            let settings = store.settings();
            (settings.output_device.clone(), settings.gapless)
        });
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
                apply_gapless(&player);
                let player = Arc::new(player);
                session::queue().connect(player.clone());
                self.player = Some(player);
                self.available = true;
                if let Some((entry, position, playing)) = resume {
                    session::queue().go_on_from(SlotId(entry.0), position, playing);
                    self.show_queue();
                }
            }
            Finished::Failed(err, first) => {
                if first {
                    session::report_error(&format!(
                        "No sound output could be opened, so playback waits for one: {err}"
                    ));
                }
                self.available = false;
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
            session::queue().disconnect();
            self.close(player);
        }
        self.available = false;
        self.open_output(resume);
    }

    fn forget_resume(&mut self) {
        if self.opening.forget_resume() {
            self.playing = false;
        }
    }

    /// Re-reads the queue and now playing (after the library loads or
    /// changes).
    fn refresh(&mut self) {
        self.show_queue();
        // A rescan may have read new ReplayGain tags for queued tracks.
        let Some(catalog) = session::catalog() else {
            return;
        };
        session::queue().refresh_gains(|id| catalog.by_id(id).map(|track| track.replaygain));
    }

    /// Shows the queue's modes and its current track.
    fn show_queue(&mut self) {
        self.show_modes();
        self.update_now_playing();
    }

    fn show_modes(&mut self) {
        let (shuffle, repeat) = {
            let queue = session::queue().get();
            (queue.shuffle(), queue.repeat())
        };
        if let Some(media) = &mut self.media {
            if shuffle != self.shuffle {
                media.set_shuffle(shuffle);
            }
            if repeat != self.repeat {
                media.set_repeat(repeat);
            }
        }
        self.shuffle = shuffle;
        self.repeat = repeat;
    }

    /// Shows the queue's current track, whether or not it is playing.
    fn update_now_playing(&mut self) {
        let (track_id, queue_index) = {
            let queue = session::queue().get();
            (
                queue.current().map(|item| item.track_id),
                queue.current_index(),
            )
        };
        let track = track_id.and_then(|id| Some(session::catalog()?.by_id(id)?.clone()));
        self.queue_index = queue_index;
        self.current_track_id = track_id;
        session::set_now_playing(track_id);
        self.has_track = track.is_some();
        let (title, artist, album) = match &track {
            Some(t) => (
                t.title.clone(),
                format::artist(t.artist.as_deref().unwrap_or_default()),
                format::album(&t.album),
            ),
            None => Default::default(),
        };
        self.title = title;
        self.artist = artist;
        self.album = album;
        if let Some(t) = &track {
            self.duration = t.duration_ms as f64 / 1000.0;
        }
        let cover_id = track.and_then(|t| t.art_id);
        self.cover_id = cover_id;
        self.show_cover();
    }

    fn cover_ready(&mut self, art_id: i64) {
        if self.cover_id == Some(art_id) {
            self.show_cover();
        }
    }

    fn show_cover(&mut self) {
        let path = self.cover_id.and_then(|id| covers::covers().path(id));
        self.cover.clone_from(&path);
        let now = NowPlaying {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            duration: self
                .has_track
                .then(|| Duration::from_secs_f64(self.duration.max(0.0))),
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

fn apply_gapless(player: &Engine) {
    log_err(player.set_gapless(with_store(|store| store.settings().gapless)));
}

fn apply_gain_source() {
    session::queue().set_gain_source(with_store(|store| gain_source(store.settings())));
}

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
