//! The `Player` QML singleton: QML's view of the [`State`] player.

use qtbridge::{QmlObject, qobject};

use crate::property::set;
use crate::qt::{QtThread, indices, track_source};
use lune_ui::services::session;
use lune_ui::services::ui_thread::Part;
use lune_ui::state::player::Player as State;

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
    state: State,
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
            state: State::default(),
        }
    }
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
        let ui = Part::new(
            QtThread(self.get_thread_handle()),
            |player: &mut Self| &mut player.state,
            Self::sync,
        );
        self.state.init(ui);
        self.sync();
    }

    // Each `source` is a list of tracks by its `TrackSource::from_name`, and
    // `rows` are some of its rows, in any order.

    /// From the main pane, replaces the queue with the whole view and plays
    /// from `row`; from the queue, plays its `row`.
    #[qslot]
    fn play(&mut self, source: String, row: i32) {
        if let (Some(source), Ok(row)) = (track_source(&source), usize::try_from(row)) {
            self.state.play(source, row);
            self.sync();
        }
    }

    /// Inserts the rows' tracks after the current track.
    #[qslot]
    fn play_next(&mut self, source: String, rows: Vec<i32>) {
        if let Some(source) = track_source(&source) {
            self.state.play_next(source, &indices(&rows));
            self.sync();
        }
    }

    #[qslot]
    fn add_to_queue(&mut self, source: String, rows: Vec<i32>) {
        if let Some(source) = track_source(&source) {
            self.state.add_to_queue(source, &indices(&rows));
            self.sync();
        }
    }

    /// `playlist` is its `ListId` as text.
    #[qslot]
    fn add_to_playlist(&mut self, source: String, rows: Vec<i32>, playlist: String) {
        if let (Some(source), Ok(playlist)) = (track_source(&source), playlist.parse()) {
            self.state
                .add_to_playlist(source, &indices(&rows), playlist);
        }
    }

    /// The rows' track ids, in list order.
    #[qslot]
    fn track_ids(&self, source: String, rows: Vec<i32>) -> Vec<i64> {
        track_source(&source)
            .map(|source| self.state.track_ids(source, &indices(&rows)))
            .unwrap_or_default()
    }

    /// The track at `row`, or -1 when it isn't in the library.
    #[qslot]
    fn track_id(&self, source: String, row: i32) -> i64 {
        track_source(&source)
            .zip(usize::try_from(row).ok())
            .and_then(|(source, row)| self.state.track_id(source, row))
            .unwrap_or(-1)
    }

    #[qslot]
    fn remove_queue_rows(&mut self, rows: Vec<i32>) {
        self.state.remove_queue_rows(&indices(&rows));
        self.sync();
    }

    /// Moves the queue's `rows`, keeping their order, to before the row now
    /// at `to`.
    #[qslot]
    fn move_queue_rows(&mut self, rows: Vec<i32>, to: i32) {
        if let Ok(to) = usize::try_from(to) {
            self.state.move_queue_rows(&indices(&rows), to);
            self.sync();
        }
    }

    #[qslot]
    fn clear_queue(&mut self) {
        self.state.clear_queue();
        self.sync();
    }

    #[qslot(qml_name = "setShuffle")]
    fn set_shuffle_from_qml(&mut self, on: bool) {
        self.state.set_shuffle(on);
        self.sync();
    }

    /// Off, then all, then one.
    #[qslot]
    fn cycle_repeat(&mut self) {
        self.state.cycle_repeat();
        self.sync();
    }

    #[qslot]
    fn toggle_pause(&mut self) {
        self.state.toggle_pause();
        self.sync();
    }

    #[qslot]
    fn next(&mut self) {
        self.state.next();
    }

    #[qslot]
    fn previous(&mut self) {
        self.state.previous();
    }

    #[qslot]
    fn seek(&mut self, seconds: f64) {
        self.state.seek(seconds);
        self.sync();
    }

    /// Seeks `seconds` (negative for back) from the position.
    #[qslot]
    fn seek_by(&mut self, seconds: f64) {
        self.state.seek_by(seconds);
        self.sync();
    }

    /// `volume` is 0 to 1, the slider's position.
    #[qslot(qml_name = "setVolume")]
    fn set_volume_from_qml(&mut self, volume: f64) {
        self.state.set_volume(volume);
        self.sync();
    }

    #[qslot]
    fn toggle_mute(&mut self) {
        self.state.toggle_mute();
        self.sync();
    }

    /// `seconds` as the time beside the seek bar.
    #[qslot]
    fn clock(&self, seconds: f64) -> String {
        self.state.clock(seconds)
    }
}

impl Player {
    /// Tells QML what changed in the state.
    fn sync(&mut self) {
        let state = &self.state;
        let available = state.available();
        let playing = state.playing();
        let queue_index = state
            .queue_index()
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1);
        let current_track_id = state.current_track_id().unwrap_or(-1);
        let has_track = state.has_track();
        let title = state.title().to_owned();
        let artist = state.artist().to_owned();
        let album = state.album().to_owned();
        let duration = state.duration();
        let cover = state
            .cover()
            .and_then(crate::qt::file_url)
            .map(|url| url.to_qstring().to_string())
            .unwrap_or_default();
        let position = state.position();
        let shuffle = state.shuffle();
        let repeat = i32::try_from(state.repeat().index()).unwrap_or(0);
        let volume = state.volume();
        let muted = state.muted();
        set!(self.available, available_changed, available);
        set!(self.playing, playing_changed, playing);
        set!(self.shuffle, shuffle_changed, shuffle);
        set!(self.repeat, repeat_changed, repeat);
        set!(self.queue_index, queue_index_changed, queue_index);
        set!(
            self.current_track_id,
            current_track_id_changed,
            current_track_id
        );
        set!(self.has_track, has_track_changed, has_track);
        set!(self.title, title_changed, title);
        set!(self.artist, artist_changed, artist);
        set!(self.album, album_changed, album);
        set!(self.duration, duration_changed, duration);
        set!(self.cover, cover_changed, cover);
        set!(self.position, position_changed, position);
        set!(self.volume, volume_changed, volume);
        set!(self.muted, muted_changed, muted);
    }
}
