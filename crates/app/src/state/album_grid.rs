//! The main pane's albums (`session::view`) as a grid: each row holds up to
//! `columns` albums, so the UI can open an album's tracks between two rows.

use std::ops::Range;
use std::rc::Rc;

use lune_core::{Catalog, View};

use crate::services::covers::{self, CoverRows};
use crate::services::session;
use crate::state::albums::{self, Album, album_at};

/// A grid row: its albums' indices in the view.
type GridRow = Range<usize>;

/// One grid row's albums.
pub struct Tiles<'a> {
    pub albums: Vec<Album<'a>>,
    /// The open album's place in the row.
    pub open_tile: Option<usize>,
}

pub struct AlbumGrid {
    columns: usize,
    /// Off while the grid is hidden, so it holds no albums and skips
    /// reloading on every view change.
    active: bool,
    catalog: Option<Rc<Catalog>>,
    view: Rc<View>,
    cover_rows: CoverRows,
    /// The open album, of the view's albums.
    open: Option<usize>,
    open_album_id: Option<i64>,
    playing: Option<i64>,
}

impl Default for AlbumGrid {
    fn default() -> Self {
        Self {
            columns: 1,
            active: false,
            open: None,
            open_album_id: None,
            playing: session::now_playing(),
            catalog: None,
            view: Rc::default(),
            cover_rows: CoverRows::new(),
        }
    }
}

impl AlbumGrid {
    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn active(&self) -> bool {
        self.active
    }

    /// The album whose tracks show between two rows. It closes when the
    /// grid is reset or the album leaves the view.
    pub fn open_album_id(&self) -> Option<i64> {
        self.open_album_id
    }

    /// The grid `columns` wide from the session's view as it is now, or
    /// empty unless `active`. `reset` closes the open album.
    pub fn reloaded(&self, columns: usize, active: bool, reset: bool) -> Self {
        let columns = columns.max(1);
        let (view, catalog) = if active {
            (session::view(), session::catalog())
        } else {
            (Rc::default(), None)
        };
        let cover_rows = catalog
            .as_deref()
            .map(|catalog| grid_cover_rows(catalog, &view, columns))
            .unwrap_or_default();
        let open = still_open(catalog.as_deref(), &view, self.open_album_id, reset);
        let open_album_id = open.and_then(|album| album_id(catalog.as_deref()?, &view, album));
        Self {
            columns,
            active,
            catalog,
            view,
            cover_rows,
            open,
            open_album_id,
            playing: self.playing,
        }
    }

    pub fn row_count(&self) -> usize {
        self.view.albums.len().div_ceil(self.columns)
    }

    pub fn row(&self, row: usize) -> Option<Tiles<'_>> {
        let albums = grid_row(self.view.albums.len(), self.columns, row)?;
        Some(Tiles {
            open_tile: open_tile(self.open, &albums),
            albums: albums
                .filter_map(|album| {
                    album_at(self.catalog.as_deref(), &self.view, album, self.playing)
                })
                .collect(),
        })
    }

    pub fn cover_rows(&self) -> &CoverRows {
        &self.cover_rows
    }

    /// Follows the track playing. Returns the rows that hold the new one's
    /// tile or the old one's.
    pub fn now_playing(&mut self) -> Vec<i32> {
        let playing = session::now_playing();
        let ids: Vec<i64> = [self.playing, playing].into_iter().flatten().collect();
        let rows = self.rows_of(albums::albums_showing(
            self.catalog.as_deref(),
            &self.view,
            &ids,
        ));
        self.playing = playing;
        rows
    }

    /// Opens album `album_id`, or closes it if it is open. Returns the rows
    /// that changed, or `None` if nothing did.
    pub fn toggle_album(&mut self, album_id: i64) -> Option<Vec<i32>> {
        let open = if self.open_album_id == Some(album_id) {
            None
        } else {
            album_index(self.catalog.as_deref(), &self.view, album_id)
        };
        self.set_open(open)
    }

    /// Returns the rows that changed, or `None` if nothing did.
    pub fn close_album(&mut self) -> Option<Vec<i32>> {
        self.set_open(None)
    }

    fn set_open(&mut self, open: Option<usize>) -> Option<Vec<i32>> {
        if open == self.open {
            return None;
        }
        let rows = self.rows_of([self.open, open].into_iter().flatten());
        self.open_album_id =
            open.and_then(|album| album_id(self.catalog.as_deref()?, &self.view, album));
        self.open = open;
        Some(rows)
    }

    /// The rows holding `albums`, which are in order.
    fn rows_of(&self, albums: impl IntoIterator<Item = usize>) -> Vec<i32> {
        let mut rows: Vec<i32> = albums
            .into_iter()
            .filter_map(|album| i32::try_from(album / self.columns).ok())
            .collect();
        rows.dedup();
        rows
    }

    /// The row that now holds the first album of row `row` of a grid that
    /// was `columns` wide.
    pub fn relaid_row(&self, row: usize, columns: usize) -> usize {
        row_holding(row, columns.max(1), self.columns)
    }
}

fn album_id(catalog: &Catalog, view: &View, album: usize) -> Option<i64> {
    let first = *view.tracks.get(view.albums.get(album)?.start)?;
    Some(catalog.track(first)?.album_id)
}

fn album_index(catalog: Option<&Catalog>, view: &View, album_id: i64) -> Option<usize> {
    let catalog = catalog?;
    (0..view.albums.len()).find(|&album| self::album_id(catalog, view, album) == Some(album_id))
}

/// The open album after the grid reloads: none after a reset, else album
/// `open` wherever it now is, if it is still there.
fn still_open(
    catalog: Option<&Catalog>,
    view: &View,
    open: Option<i64>,
    reset: bool,
) -> Option<usize> {
    open.filter(|_| !reset)
        .and_then(|id| album_index(catalog, view, id))
}

/// The open album's place in the grid row of `albums`.
fn open_tile(open: Option<usize>, albums: &GridRow) -> Option<usize> {
    open.filter(|album| albums.contains(album))
        .map(|album| album - albums.start)
}

/// The row of a grid `new_columns` wide that holds the first album of row
/// `row` of one `old_columns` wide.
fn row_holding(row: usize, old_columns: usize, new_columns: usize) -> usize {
    row.saturating_mul(old_columns) / new_columns.max(1)
}

fn grid_row(albums: usize, columns: usize, row: usize) -> Option<GridRow> {
    let start = row.checked_mul(columns)?;
    (start < albums).then(|| start..albums.min(start + columns))
}

fn grid_cover_rows(catalog: &Catalog, view: &View, columns: usize) -> CoverRows {
    let mut rows = covers::rows_by_cover(
        (0..view.albums.len()).map(|album| albums::album_cover(catalog, view, album)),
    );
    for grid_rows in rows.values_mut() {
        for row in grid_rows.iter_mut() {
            *row /= i32::try_from(columns).unwrap_or(i32::MAX);
        }
        grid_rows.dedup();
    }
    rows
}

#[cfg(test)]
#[path = "../tests/state/album_grid_test.rs"]
mod tests;
