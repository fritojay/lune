//! The player controller: transport, now playing, and every queue edit. Each
//! edit tells the engine (`queue_changed`) so a pre-buffered next track that
//! is no longer next is dropped, then emits `queueEdited` and saves.

mod opening;
mod volume;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lune_core::{ListId, Queue, SlotId, TrackRef, gain_source};
use lune_engine::{EntryId, OutputKind, PlaybackState, Player as Engine, PlayerConfig};
use qtbridge::{QmlObject, qobject};

use self::opening::{Finished, Opening, Resume, resume_from};
use self::volume::Volume;
use crate::api::preferences::with_store;
use crate::platform::media_controls::{self, MediaCommand, MediaControls, NowPlaying, Playback};
use crate::services::covers;
use crate::services::format;
use crate::services::property::set;
use crate::services::selection::{Selection, index, queue_slots, selected_tracks, selection};
use crate::services::session::{self, Change, Save};
use crate::services::ticker;

pub struct Player {
    available: bool,
    playing: bool,
    has_track: bool,
    position: f64,
    duration: f64,
    title: String,
    artist: String,
    album: String,
    /// The cover's `file:` URL, or empty.
    cover: String,
    current_track_id: i64,
    queue_index: i32,
    shuffle: bool,
    repeat: i32,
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
            cover: String::new(),
            current_track_id: -1,
            queue_index: -1,
            shuffle: false,
            repeat: 0,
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

#[qobject(Singleton, ConvertToCamelCase)]
impl Player {
    qproperty!("available", Read = available, Notify = available_changed);
    qproperty!("playing", Read = playing, Notify = playing_changed);
    qproperty!("hasTrack", Read = has_track, Notify = has_track_changed);
    qproperty!("position", Read = position, Notify = position_changed);
    qproperty!("duration", Read = duration, Notify = duration_changed);
    qproperty!("title", Read = title, Notify = title_changed);
    qproperty!("artist", Read = artist, Notify = artist_changed);
    qproperty!("album", Read = album, Notify = album_changed);
    qproperty!("cover", Read = cover, Notify = cover_changed);
    qproperty!(
        "currentTrackId",
        Read = current_track_id,
        Notify = current_track_id_changed
    );
    qproperty!(
        "queueIndex",
        Read = queue_index,
        Notify = queue_index_changed
    );
    qproperty!("shuffle", Read = shuffle, Notify = shuffle_changed);
    // `Repeat::index`: 0 off, 1 all, 2 one.
    qproperty!("repeat", Read = repeat, Notify = repeat_changed);
    qproperty!("volume", Read = volume, Notify = volume_changed);
    qproperty!("muted", Read = muted, Notify = muted_changed);

    #[qsignal]
    fn available_changed(&mut self);
    #[qsignal]
    fn playing_changed(&mut self);
    #[qsignal]
    fn has_track_changed(&mut self);
    #[qsignal]
    fn position_changed(&mut self);
    #[qsignal]
    fn duration_changed(&mut self);
    #[qsignal]
    fn title_changed(&mut self);
    #[qsignal]
    fn artist_changed(&mut self);
    #[qsignal]
    fn album_changed(&mut self);
    #[qsignal]
    fn cover_changed(&mut self);
    #[qsignal]
    fn current_track_id_changed(&mut self);
    #[qsignal]
    fn queue_index_changed(&mut self);
    #[qsignal]
    fn shuffle_changed(&mut self);
    #[qsignal]
    fn repeat_changed(&mut self);
    #[qsignal]
    fn volume_changed(&mut self);
    #[qsignal]
    fn muted_changed(&mut self);

    fn available(&self) -> bool {
        self.available
    }

    fn playing(&self) -> bool {
        self.playing
    }

    fn has_track(&self) -> bool {
        self.has_track
    }

    fn position(&self) -> f64 {
        self.position
    }

    fn duration(&self) -> f64 {
        self.duration
    }

    fn title(&self) -> &String {
        &self.title
    }

    fn artist(&self) -> &String {
        &self.artist
    }

    fn album(&self) -> &String {
        &self.album
    }

    fn cover(&self) -> &String {
        &self.cover
    }

    fn current_track_id(&self) -> i64 {
        self.current_track_id
    }

    fn queue_index(&self) -> i32 {
        self.queue_index
    }

    fn shuffle(&self) -> bool {
        self.shuffle
    }

    fn repeat(&self) -> i32 {
        self.repeat
    }

    fn volume(&self) -> f64 {
        self.volume
    }

    fn muted(&self) -> bool {
        self.muted
    }

    /// Opens the audio output and starts following playback.
    #[qslot]
    fn init(&mut self) {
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
        if let Err(err) = ticker::every(self.get_thread_handle(), interval, Self::poll) {
            session::report_error(&format!("Playback can't be followed: {err}"));
        }
        covers::on_ready(self.get_thread_handle(), Self::cover_ready);
        // Created on the Qt (main) thread, as macOS requires.
        let qt_thread = self.get_thread_handle();
        let media = media_controls::system(move |command| {
            qt_thread.invoke_mut(move |player| player.media_command(command));
        });
        self.media = media;
        let output = self.volume_state().output();
        if let Some(media) = &mut self.media {
            media.set_volume(output);
        }
        session::on_change(self.get_thread_handle(), Change::Catalog, Self::refresh);
        session::on_change(
            self.get_thread_handle(),
            Change::QueueForgot,
            |controller| {
                controller.edited(Save::Queue);
            },
        );
        session::on_change(self.get_thread_handle(), Change::OutputDevice, Self::reopen);
        session::on_change(self.get_thread_handle(), Change::Gapless, |controller| {
            if let Some(player) = &controller.player {
                apply_gapless(player);
            }
        });
        session::on_change(self.get_thread_handle(), Change::ReplayGain, |controller| {
            apply_gain_source();
            if let Some(player) = &controller.player {
                log_err(player.regain());
            }
        });
    }

    // Each `source` is a list of tracks by its name in `Selection::new`, and
    // `rows` are some of its rows, in any order.

    /// From the main pane, replaces the queue with the whole view and plays
    /// from `row`; from the queue, plays its `row`.
    #[qslot]
    fn play(&mut self, source: String, row: i32) {
        match Selection::new(&source, [row]) {
            Some(Selection::View(rows)) if !rows.is_empty() => self.play_view(rows[0]),
            Some(Selection::Queue(rows)) if !rows.is_empty() => self.play_queue_row(rows[0]),
            _ => {}
        }
    }

    /// Inserts the rows' tracks after the current track.
    #[qslot]
    fn play_next(&mut self, source: String, rows: Vec<i32>) {
        self.insert(&source, &rows, Queue::play_next);
    }

    #[qslot]
    fn add_to_queue(&mut self, source: String, rows: Vec<i32>) {
        self.insert(&source, &rows, Queue::add);
    }

    /// `playlist` is its `ListId` as text.
    #[qslot]
    fn add_to_playlist(&mut self, source: String, rows: Vec<i32>, playlist: String) {
        let (Some(tracks), Ok(id)) = (
            selection(&source, &rows).and_then(|s| selected_tracks(&s)),
            playlist.parse::<ListId>(),
        ) else {
            return;
        };
        let track_ids: Vec<i64> = tracks.into_iter().map(|t| t.id).collect();
        if !track_ids.is_empty() {
            session::edit_playlists(|playlists| {
                if let Some(playlist) = playlists.iter_mut().find(|p| p.id == id) {
                    playlist.track_ids.extend(track_ids);
                }
            });
        }
    }

    /// The rows' track ids, in list order.
    #[qslot]
    fn track_ids(&self, source: String, rows: Vec<i32>) -> Vec<i64> {
        selection(&source, &rows)
            .and_then(|s| selected_tracks(&s))
            .unwrap_or_default()
            .into_iter()
            .map(|track| track.id)
            .collect()
    }

    /// The track at `row`, or -1 when it isn't in the library.
    #[qslot]
    fn track_id(&self, source: String, row: i32) -> i64 {
        let catalog = session::catalog();
        Selection::new(&source, [row])
            .and_then(|selection| selected_tracks(&selection)?.first().map(|t| t.id))
            .filter(|&id| catalog.is_some_and(|c| c.by_id(id).is_some()))
            .unwrap_or(-1)
    }

    #[qslot]
    fn remove_queue_rows(&mut self, rows: Vec<i32>) {
        {
            let mut queue = session::lock_queue();
            let slots = queue_slots(&queue, &rows);
            queue.remove(&slots);
        }
        self.edited(Save::Queue);
    }

    /// Moves the queue's `rows`, keeping their order, to before the row now
    /// at `to`.
    #[qslot]
    fn move_queue_rows(&mut self, rows: Vec<i32>, to: i32) {
        let Some(to) = index(to) else {
            return;
        };
        {
            let mut queue = session::lock_queue();
            let slots = queue_slots(&queue, &rows);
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

    fn insert(&mut self, source: &str, rows: &[i32], insert: fn(&mut Queue, Vec<TrackRef>)) {
        let Some(tracks) = selection(source, rows).and_then(|s| selected_tracks(&s)) else {
            return;
        };
        insert(&mut session::lock_queue(), tracks);
        self.edited(Save::Queue);
    }

    #[qslot]
    fn clear_queue(&mut self) {
        session::lock_queue().clear();
        self.forget_resume();
        if let Some(player) = &self.player {
            log_err(player.stop());
        }
        self.edited(Save::Queue);
    }

    #[qslot(qml_name = "setShuffle")]
    fn set_shuffle_from_qml(&mut self, on: bool) {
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
    #[qslot]
    fn cycle_repeat(&mut self) {
        {
            let mut queue = session::lock_queue();
            let repeat = queue.repeat().next();
            queue.set_repeat(repeat);
        }
        // What plays next may change, so the engine re-checks it.
        self.edited(Save::Cursor);
    }

    #[qslot]
    fn toggle_pause(&mut self) {
        let Some(player) = &self.player else {
            if let Some(playing) = self.opening.toggle_resume() {
                set!(self.playing, playing_changed, playing);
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

    #[qslot]
    fn next(&mut self) {
        if let Some(player) = &self.player {
            log_err(player.next());
        }
    }

    #[qslot]
    fn previous(&mut self) {
        if let Some(player) = &self.player {
            log_err(player.previous());
        }
    }

    #[qslot]
    fn seek(&mut self, seconds: f64) {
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
    #[qslot]
    fn seek_by(&mut self, seconds: f64) {
        let target = (self.position + seconds).clamp(0.0, self.duration.max(0.0));
        self.seek(target);
    }

    /// `volume` is 0 to 1, the slider's position.
    #[qslot(qml_name = "setVolume")]
    fn set_volume_from_qml(&mut self, volume: f64) {
        let mut state = self.volume_state();
        state.set_level(volume);
        self.apply_volume(state);
    }

    #[qslot]
    fn toggle_mute(&mut self) {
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
        set!(self.volume, volume_changed, state.level);
        set!(self.muted, muted_changed, state.muted);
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
            MediaCommand::Seek(position) => self.seek(position.as_secs_f64()),
            MediaCommand::SeekBy(seconds) => self.seek_by(seconds),
            MediaCommand::SetVolume(volume) => self.set_volume_from_qml(volume),
        }
    }

    /// `seconds` as the time beside the seek bar.
    #[qslot]
    fn clock(&self, seconds: f64) -> String {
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
        set!(self.playing, playing_changed, playing);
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
        set!(self.position, position_changed, position.as_secs_f64());
        if let Some(duration) = status.duration {
            set!(self.duration, duration_changed, duration.as_secs_f64());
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
        let qt_thread = self.get_thread_handle();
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
                qt_thread.invoke_mut(move |player| player.opened(opened));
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
                set!(self.available, available_changed, true);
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
                set!(self.available, available_changed, false);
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
        set!(self.available, available_changed, false);
        self.open_output(resume);
    }

    fn forget_resume(&mut self) {
        if self.opening.forget_resume() {
            set!(self.playing, playing_changed, false);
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
        set!(self.shuffle, shuffle_changed, shuffle);
        let repeat = i32::try_from(repeat.index()).unwrap_or(0);
        set!(self.repeat, repeat_changed, repeat);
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
        set!(
            self.queue_index,
            queue_index_changed,
            queue_index
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1)
        );
        set!(
            self.current_track_id,
            current_track_id_changed,
            track_id.unwrap_or(-1)
        );
        session::set_now_playing(track_id);
        set!(self.has_track, has_track_changed, track.is_some());
        let (title, artist, album) = match &track {
            Some(t) => (
                t.title.clone(),
                format::artist(t.artist.as_deref().unwrap_or_default()),
                format::album(&t.album),
            ),
            None => Default::default(),
        };
        set!(self.title, title_changed, title);
        set!(self.artist, artist_changed, artist);
        set!(self.album, album_changed, album);
        if let Some(t) = &track {
            set!(
                self.duration,
                duration_changed,
                t.duration_ms as f64 / 1000.0
            );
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
        let url = path
            .as_deref()
            .and_then(crate::qt::file_url)
            .map(|url| url.to_qstring().to_string())
            .unwrap_or_default();
        set!(self.cover, cover_changed, url);
        let now = NowPlaying {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            duration: self
                .has_track
                .then(|| Duration::from_secs_f64(self.duration.max(0.0))),
            cover: path.as_deref().and_then(media_controls::cover_url),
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
