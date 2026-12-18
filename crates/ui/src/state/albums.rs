//! The main pane's track list (`session::view`), one row per album so the
//! UI can draw the cover beside the album's tracks. A track's place in the
//! view is its album's first index plus its position in the album. With
//! `one_album` set, it shows only the view's rows of one album.

use std::ops::Range;
use std::rc::Rc;

use lune_core::{Catalog, ListTrack, SortColumn, View, file_type};

use crate::services::covers::{self, CoverRows};
use crate::services::format;
use crate::services::session;
use crate::state::columns;

/// Most tracks one row shows. An album is one delegate with a row per
/// track, so a huge one (such as untagged files, which all share one album)
/// would be built whole, and kept, as soon as any of it scrolls into view.
/// Even, so stripes carry on across an album's rows.
pub const MAX_ROW_TRACKS: usize = 64;

/// A model row: some of the tracks of one of the view's albums.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub album: usize,
    /// Of the view's tracks.
    pub tracks: Range<usize>,
}

/// The part of an album of the view one row shows.
pub struct Album<'a> {
    catalog: &'a Catalog,
    view: &'a View,
    /// The whole album, of the view's tracks.
    range: Range<usize>,
    part: Range<usize>,
    first: &'a ListTrack,
    /// The track playing, wherever it is.
    playing: Option<i64>,
    /// The columns `trackColumns` holds.
    columns: &'a [SortColumn],
}

impl Album<'_> {
    pub fn tracks(&self, range: Range<usize>) -> Vec<&ListTrack> {
        self.view.tracks[range]
            .iter()
            .filter_map(|&i| self.catalog.track(i))
            .collect()
    }

    /// The tracks this row shows.
    pub fn shown(&self) -> Vec<&ListTrack> {
        self.tracks(self.part.clone())
    }

    /// Whether the row starts its album.
    pub fn is_header(&self) -> bool {
        self.part.start == self.range.start
    }

    /// Of the tracks shown.
    pub fn playing_index(&self) -> Option<usize> {
        let playing = self.playing?;
        self.shown().iter().position(|t| t.id == playing)
    }

    /// Whether the row ends its album.
    pub fn is_footer(&self) -> bool {
        self.part.end == self.range.end
    }

    pub fn title(&self) -> String {
        format::album(&self.first.album)
    }

    pub fn artist(&self) -> String {
        format::artist(&self.first.album_artist)
    }

    pub fn year(&self) -> String {
        format::year(self.first.album_year)
    }

    pub fn genre(&self) -> &str {
        self.first.album_genre.as_deref().unwrap_or_default()
    }

    /// Of the whole album.
    pub fn duration(&self) -> String {
        total_duration(&self.tracks(self.range.clone()))
    }

    /// Shown only on the album's first row.
    pub fn cover(&self) -> Option<i64> {
        shown_cover(self.view, self.first).filter(|_| self.is_header())
    }

    pub fn album_id(&self) -> i64 {
        self.first.album_id
    }

    /// The first track shown, of the view's tracks.
    pub fn first_index(&self) -> usize {
        self.part.start
    }

    pub fn track_count(&self) -> usize {
        self.part.len()
    }

    pub fn album_track_count(&self) -> usize {
        self.range.len()
    }

    /// The tracks shown that start a disc, with its number. Empty for an
    /// album of one disc, and in a flat view, which can mix albums.
    pub fn disc_starts(&self) -> Vec<(usize, u32)> {
        if self.view.flat || !self.catalog.is_multi_disc(self.first.album_id) {
            return Vec::new();
        }
        let disc = |index: usize| {
            let track = self.catalog.track(*self.view.tracks.get(index)?)?;
            Some(track.disc_no.unwrap_or(1))
        };
        self.part
            .clone()
            .enumerate()
            .filter(|&(_, index)| index == self.range.start || disc(index) != disc(index - 1))
            .filter_map(|(i, index)| Some((i, disc(index)?)))
            .collect()
    }

    /// Each shown column's text for each track shown.
    pub fn track_columns(&self) -> Vec<(SortColumn, Vec<String>)> {
        let tracks = self.shown();
        let show_disc = |t: &ListTrack| self.view.flat && self.catalog.is_multi_disc(t.album_id);
        self.columns
            .iter()
            .map(|&column| {
                let texts = tracks
                    .iter()
                    .map(|t| column_text(column, t, show_disc(t)))
                    .collect();
                (column, texts)
            })
            .collect()
    }
}

pub struct AlbumList {
    one_album: bool,
    album_id: Option<i64>,
    catalog: Option<Rc<Catalog>>,
    view: Rc<View>,
    rows: Vec<Row>,
    /// The rows showing each cover, so a finished cover doesn't scan every album.
    cover_rows: CoverRows,
    playing: Option<i64>,
    shown_columns: Vec<SortColumn>,
}

impl Default for AlbumList {
    fn default() -> Self {
        Self {
            playing: session::now_playing(),
            shown_columns: shown_columns(),
            one_album: false,
            album_id: None,
            catalog: None,
            view: Rc::default(),
            rows: Vec::new(),
            cover_rows: CoverRows::new(),
        }
    }
}

impl AlbumList {
    pub fn one_album(&self) -> bool {
        self.one_album
    }

    /// With [`Self::one_album`], the album shown; `None` shows none.
    pub fn album_id(&self) -> Option<i64> {
        self.album_id
    }

    /// Takes effect at the next [`Self::reloaded`].
    pub fn set_shown(&mut self, one_album: bool, album_id: Option<i64>) {
        self.one_album = one_album;
        self.album_id = album_id;
    }

    /// The list from the session's view as it is now.
    pub fn reloaded(&self) -> Self {
        let (one_album, album_id) = (self.one_album, self.album_id);
        let view = session::view();
        let catalog = session::catalog();
        let rows = shown_rows(catalog.as_deref(), &view, one_album, album_id);
        let cover_rows = catalog
            .as_deref()
            .map(|catalog| cover_rows(catalog, &view, &rows))
            .unwrap_or_default();
        Self {
            one_album,
            album_id,
            catalog,
            view,
            rows,
            cover_rows,
            playing: self.playing,
            shown_columns: self.shown_columns.clone(),
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The columns each track row shows, in order.
    pub fn shown_columns(&self) -> &[SortColumn] {
        &self.shown_columns
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn album_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| is_header(&self.view, row))
            .count()
    }

    pub fn get(&self, row: usize) -> Option<Album<'_>> {
        row_at(
            self.catalog.as_deref(),
            &self.view,
            self.rows.get(row)?,
            self.playing,
            &self.shown_columns,
        )
    }

    pub fn cover_rows(&self) -> &CoverRows {
        &self.cover_rows
    }

    /// Follows the track playing. Returns the rows that show the new one or
    /// the old.
    pub fn now_playing(&mut self) -> Vec<usize> {
        let playing = session::now_playing();
        let ids: Vec<i64> = [self.playing, playing].into_iter().flatten().collect();
        let rows = rows_showing(self.catalog.as_deref(), &self.view, &self.rows, &ids);
        self.playing = playing;
        rows
    }

    /// Follows the columns shown; every row changes.
    pub fn columns_changed(&mut self) {
        self.shown_columns = shown_columns();
    }
}

/// Album `album` of `view` whole, with no `trackColumns`.
pub fn album_at<'a>(
    catalog: Option<&'a Catalog>,
    view: &'a View,
    album: usize,
    playing: Option<i64>,
) -> Option<Album<'a>> {
    let range = view.albums.get(album)?.clone();
    row_at(
        catalog,
        view,
        &Row {
            album,
            tracks: range,
        },
        playing,
        &[],
    )
}

pub fn row_at<'a>(
    catalog: Option<&'a Catalog>,
    view: &'a View,
    row: &Row,
    playing: Option<i64>,
    columns: &'a [SortColumn],
) -> Option<Album<'a>> {
    let catalog = catalog?;
    Some(Album {
        catalog,
        view,
        range: view.albums.get(row.album)?.clone(),
        part: row.tracks.clone(),
        first: first_track(Some(catalog), view, row.album)?,
        playing,
        columns,
    })
}

pub fn rows_showing(
    catalog: Option<&Catalog>,
    view: &View,
    rows: &[Row],
    ids: &[i64],
) -> Vec<usize> {
    (0..rows.len())
        .filter(|&row| shows(catalog, view, &rows[row].tracks, ids))
        .collect()
}

pub fn albums_showing(catalog: Option<&Catalog>, view: &View, ids: &[i64]) -> Vec<usize> {
    (0..view.albums.len())
        .filter(|&album| shows(catalog, view, &view.albums[album], ids))
        .collect()
}

fn shows(catalog: Option<&Catalog>, view: &View, tracks: &Range<usize>, ids: &[i64]) -> bool {
    let (Some(catalog), Some(tracks)) = (catalog, view.tracks.get(tracks.clone())) else {
        return false;
    };
    tracks
        .iter()
        .filter_map(|&i| catalog.track(i))
        .any(|t| ids.contains(&t.id))
}

fn is_header(view: &View, row: &Row) -> bool {
    view.albums
        .get(row.album)
        .is_some_and(|album| album.start == row.tracks.start)
}

/// The first track of album `row` in `view`; its fields describe the album.
fn first_track<'a>(catalog: Option<&'a Catalog>, view: &View, row: usize) -> Option<&'a ListTrack> {
    let start = view.albums.get(row)?.start;
    catalog?.track(*view.tracks.get(start)?)
}

fn column_text(column: SortColumn, track: &ListTrack, show_disc: bool) -> String {
    match column {
        SortColumn::TrackNumber => format::track_number(track.disc_no, track.track_no, show_disc),
        SortColumn::Title => track.title.clone(),
        SortColumn::Artist => track_artist(track),
        SortColumn::Duration => format::duration(track.duration_ms),
        SortColumn::FileType => file_type(&track.codec),
        SortColumn::BitRate => format::bit_rate(track.bitrate_kbps),
    }
}

/// The track's artist, else its album's.
fn track_artist(track: &ListTrack) -> String {
    match track.artist.as_deref() {
        Some(artist) if !artist.trim().is_empty() => format::artist(artist),
        _ => format::artist(&track.album_artist),
    }
}

fn shown_columns() -> Vec<SortColumn> {
    columns::shown(&session::hidden_columns())
        .map(|column| column.column)
        .collect()
}

/// The length of the tracks shown, or empty when none of them has a known
/// length (lofty reports 0).
fn total_duration(tracks: &[&ListTrack]) -> String {
    let total: u64 = tracks.iter().map(|t| t.duration_ms).sum();
    if total == 0 {
        String::new()
    } else {
        format::long_duration(total)
    }
}

/// The cover of the album starting with `first`. A flat view is a track
/// list without covers, so asking for one would only queue thumbnails
/// nobody sees.
fn shown_cover(view: &View, first: &ListTrack) -> Option<i64> {
    first.art_id.filter(|_| !view.flat)
}

/// The rows of `view`'s albums: with `one_album`, album `album_id` (none
/// for `None`) whole, otherwise every album split into parts of at most
/// [`MAX_ROW_TRACKS`]. One album is shown in a column that makes all of its
/// rows at once, so splitting it gains nothing.
fn shown_rows(
    catalog: Option<&Catalog>,
    view: &View,
    one_album: bool,
    album_id: Option<i64>,
) -> Vec<Row> {
    let shown = |album: usize| {
        !one_album
            || first_track(catalog, view, album).is_some_and(|t| Some(t.album_id) == album_id)
    };
    let part = if one_album {
        usize::MAX
    } else {
        MAX_ROW_TRACKS
    };
    (0..view.albums.len())
        .filter(|&album| shown(album))
        .flat_map(|album| {
            let range = view.albums[album].clone();
            range.clone().step_by(part).map(move |start| Row {
                album,
                tracks: start..range.end.min(start.saturating_add(part)),
            })
        })
        .collect()
}

pub fn album_cover(catalog: &Catalog, view: &View, album: usize) -> Option<i64> {
    first_track(Some(catalog), view, album).and_then(|t| shown_cover(view, t))
}

/// For each cover, the `rows` that show it: the first of each album's.
fn cover_rows(catalog: &Catalog, view: &View, rows: &[Row]) -> CoverRows {
    covers::rows_by_cover(rows.iter().map(|row| {
        is_header(view, row)
            .then(|| album_cover(catalog, view, row.album))
            .flatten()
    }))
}

#[cfg(test)]
#[path = "../tests/state/albums_test.rs"]
mod tests;
