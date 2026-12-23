//! The player controller: transport, now playing, and every queue edit. Each
//! edit tells the engine (`queue_changed`) so a pre-buffered next track that
//! is no longer next is dropped, then notifies `session::queue_edited` and
//! saves.

mod opening;
mod volume;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lune_core::{ListId, Queue, Repeat, SlotId, TrackRef, gain_source};
use lune_engine::{EntryId, OutputKind, PlaybackState, Player as Engine, PlayerConfig};

use self::opening::{Finished, Opening, Resume, resume_from};
use self::volume::Volume;
use crate::platform::media_controls::{self, MediaCommand, MediaControls, NowPlaying, Playback};
use crate::services::covers;
use crate::services::format;
use crate::services::selection::{Selection, TrackSource, queue_slots, selected_tracks};
use crate::services::session::{self, Change, Save};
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
    player: Option<Engine>,
    closing: Vec<JoinHandle<()>>,
    opening: Opening,
    playing_entry: Option<EntryId>,
    playthrough: u64,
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
            playing_entry: None,
            playthrough: 0,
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
    fn close(&mut self, player: Engine) {
        self.closing.extend(close(player));
    }
}

impl Drop for Player {
    /// The app is quitting: it doesn't wait for the output to close.
    fn drop(&mut self) {
        if let Some(player) = self.player.take() {
            drop(close(player));
        }
    }
}

/// Drops `player` on its own thread, never on the UI thread: dropping one
/// waits for its output thread, which waits for the sound server, and that
/// may have stopped answering.
fn close(player: Engine) -> Option<JoinHandle<()>> {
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
        session::on_change(ui.clone(), Change::QueueForgot, |controller| {
            controller.edited(Save::Queue);
        })
        .detach();
        session::on_change(ui.clone(), Change::OutputDevice, Self::reopen).detach();
        session::on_change(ui.clone(), Change::Gapless, |controller| {
            if let Some(player) = &controller.player {
                apply_gapless(player);
            }
        })
        .detach();
        session::on_change(ui.clone(), Change::ReplayGain, |controller| {
            apply_gain_source();
            if let Some(player) = &controller.player {
                log_err(player.regain());
            }
        })
        .detach();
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
        self.insert(source, rows, Queue::play_next);
    }

    pub fn add_to_queue(&mut self, source: TrackSource, rows: &[usize]) {
        self.insert(source, rows, Queue::add);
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
        {
            let mut queue = session::lock_queue();
            let slots = queue_slots(&queue, rows);
            queue.remove(&slots);
        }
        self.edited(Save::Queue);
    }

    /// Moves the queue's `rows`, keeping their order, to before the row now
    /// at `to`.
    pub fn move_queue_rows(&mut self, rows: &[usize], to: usize) {
        {
            let mut queue = session::lock_queue();
            let slots = queue_slots(&queue, rows);
            queue.move_to(&slots, to);
        }
        self.edited(Save::Queue);
    }

    fn play_view(&mut self, start: usize) {
        let every_row = (0..session::view().len()).collect();
        let Some(tracks) = selected_tracks(&Selection::View(every_row)) else {
            return;
        };
        let mut queue = session::lock_queue();
        let shuffled = queue.shuffle();
        let entry = queue
            .replace(tracks, start)
            .map(|item| session::entry(item, shuffled));
        drop(queue);
        self.forget_resume();
        if let (Some(entry), Some(player)) = (entry, &self.player) {
            log_err(player.play(entry));
        }
        self.edited(Save::Queue);
    }

    fn play_queue_row(&mut self, row: usize) {
        let entry = {
            let mut queue = session::lock_queue();
            queue
                .items()
                .get(row)
                .map(|item| item.slot)
                .and_then(|slot| {
                    queue.set_current(slot);
                    let shuffled = queue.shuffle();
                    queue.current().map(|item| session::entry(item, shuffled))
                })
        };
        self.forget_resume();
        if let (Some(entry), Some(player)) = (entry, &self.player) {
            log_err(player.play(entry));
        }
        session::save(Save::Cursor);
        self.update_now_playing();
    }

    fn insert(
        &mut self,
        source: TrackSource,
        rows: &[usize],
        insert: fn(&mut Queue, Vec<TrackRef>),
    ) {
        let Some(tracks) = selected_tracks(&Selection::new(source, rows.iter().copied())) else {
            return;
        };
        insert(&mut session::lock_queue(), tracks);
        self.edited(Save::Queue);
    }

    pub fn clear_queue(&mut self) {
        session::lock_queue().clear();
        self.forget_resume();
        if let Some(player) = &self.player {
            log_err(player.stop());
        }
        self.edited(Save::Queue);
    }

    pub fn set_shuffle(&mut self, on: bool) {
        session::lock_queue().set_shuffle(on);
        // The queue is saved unshuffled, so only the shuffle flag changed.
        self.edited(Save::Cursor);
        // "Album gain, track gain on shuffle" switches gain with shuffle, in the
        // playing track too.
        if let Some(player) = &self.player {
            log_err(player.regain());
        }
    }

    /// Off, then all, then one.
    pub fn cycle_repeat(&mut self) {
        let repeat = session::lock_queue().repeat().next();
        self.set_repeat(repeat);
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        session::lock_queue().set_repeat(repeat);
        // What plays next may change, so the engine re-checks it.
        self.edited(Save::Cursor);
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
        let (entry, resume) = {
            let mut queue = session::lock_queue();
            if queue.current().is_none()
                && let Some(slot) = queue.items().first().map(|i| i.slot)
            {
                queue.set_current(slot);
            }
            let shuffled = queue.shuffle();
            let entry = queue.current().map(|item| session::entry(item, shuffled));
            (entry, queue.resume_position())
        };
        if let Some(entry) = entry {
            log_err(player.play_from(entry, resume));
        }
        self.update_now_playing();
    }

    pub fn next(&mut self) {
        if let Some(player) = &self.player {
            log_err(player.next());
        }
    }

    pub fn previous(&mut self) {
        if let Some(player) = &self.player {
            log_err(player.previous());
        }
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
                if let Some(player) = &self.player {
                    log_err(player.stop());
                }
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
        let status = self.player.as_ref().map(Engine::status);
        if self.opening.due(status.as_ref(), Instant::now()) {
            self.reopen();
            return;
        }
        let Some(status) = status else {
            return;
        };
        // The same entry with a new playthrough is a repeat.
        if status.entry != self.playing_entry || status.playthrough != self.playthrough {
            if let (Some(stopped), None) = (self.playing_entry, status.entry) {
                session::lock_queue().set_resume_position(SlotId(stopped.0), Duration::ZERO);
            }
            self.playing_entry = status.entry;
            self.playthrough = status.playthrough;
            if let Some(entry) = status.entry {
                let track_id = {
                    let mut queue = session::lock_queue();
                    queue.set_current(SlotId(entry.0));
                    queue.current().map(|item| item.track_id)
                };
                session::save(Save::TrackChanged);
                if let Some(track_id) = track_id {
                    session::record_play(track_id);
                }
            }
            self.update_now_playing();
        }
        let playing = status.state == PlaybackState::Playing;
        self.playing = playing;
        self.poll_fast.store(playing, Ordering::Relaxed);
        let position = {
            let mut queue = session::lock_queue();
            match status.entry {
                Some(entry) => {
                    queue.set_resume_position(SlotId(entry.0), status.position);
                    status.position
                }
                None => queue.resume_position(),
            }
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
                let opened = Engine::new(config, Arc::new(session::EngineQueue));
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
                self.player = Some(player);
                self.available = true;
                if let Some(resume) = resume {
                    self.go_on_from(resume);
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
            self.close(player);
        }
        // The new output starts with nothing heard, which isn't the end of
        // the track that was playing.
        self.playing_entry = None;
        self.playthrough = 0;
        self.available = false;
        self.open_output(resume);
    }

    fn forget_resume(&mut self) {
        if self.opening.forget_resume() {
            self.playing = false;
        }
    }

    fn go_on_from(&mut self, (entry, position, playing): Resume) {
        let slot = SlotId(entry.0);
        let item = {
            let mut queue = session::lock_queue();
            queue.set_resume_position(slot, position);
            let shuffled = queue.shuffle();
            queue
                .items()
                .iter()
                .find(|item| item.slot == slot)
                .map(|item| session::entry(item, shuffled))
        };
        if playing && let (Some(item), Some(player)) = (item, &self.player) {
            log_err(player.play_from(item, position));
        }
    }

    /// Re-reads the queue and now playing (after the library loads or
    /// changes).
    fn refresh(&mut self) {
        self.show_modes();
        self.update_now_playing();
        // A rescan may have read new ReplayGain tags for queued tracks.
        let Some(catalog) = session::catalog() else {
            return;
        };
        let changed = session::lock_queue()
            .refresh_gains(|id| catalog.by_id(id).map(|track| track.replaygain));
        if changed && let Some(player) = &self.player {
            log_err(player.regain());
        }
    }

    fn show_modes(&mut self) {
        let (shuffle, repeat) = {
            let queue = session::lock_queue();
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

    /// After a queue edit: the engine re-checks what's next, and `save` is saved.
    fn edited(&mut self, save: Save) {
        if let Some(player) = &self.player {
            log_err(player.queue_changed());
        }
        session::save(save);
        self.show_modes();
        self.update_now_playing();
        session::queue_edited();
    }

    /// Shows the queue's current track, whether or not it is playing.
    fn update_now_playing(&mut self) {
        let (track_id, queue_index) = {
            let queue = session::lock_queue();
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

const POLL_PLAYING: Duration = Duration::from_millis(100);
const POLL_STOPPED: Duration = Duration::from_millis(250);

fn apply_gapless(player: &Engine) {
    log_err(player.set_gapless(with_store(|store| store.settings().gapless)));
}

fn apply_gain_source() {
    session::set_gain_source(with_store(|store| gain_source(store.settings())));
}

fn log_err(result: lune_engine::Result<()>) {
    if let Err(err) = result {
        tracing::error!(%err, "playback command failed");
    }
}

#[cfg(test)]
#[path = "../../tests/state/player/mod_test.rs"]
mod tests;
