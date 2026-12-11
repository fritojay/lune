//! The in-memory track list the panes are built from: the filter pane's
//! values and the main pane's views, for any grouping, filter, and sort.

use std::cell::RefCell;
use std::cmp::{Ordering, Reverse};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::SystemTime;

use super::field::{Field, FilterValue, Key, KeyKind, TrackFilter, ValueOrder};
use super::grouping::{Grouping, Source};
use super::order::{Date, Direction, Order, TrackOrder};
use super::sort::{Sort, SortColumn};
use crate::db::unix_ns;
use crate::lists::Playlist;
use crate::normalize;
use crate::query::ListTrack;
use crate::settings::SortOrder;
use crate::window_state::BrowseState;

/// One entry of the filter pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub value: FilterValue,
    pub field: Field,
    /// The display string from the tags. Empty when the tag is missing and
    /// for `All`.
    pub label: String,
    /// For albums, the album artist.
    pub detail: Option<String>,
    pub tracks: usize,
}

impl Filter {
    /// Every value of `field`, counting `tracks`.
    pub fn all(field: Field, tracks: usize) -> Self {
        Self {
            value: FilterValue::All,
            field,
            label: String::new(),
            detail: None,
            tracks,
        }
    }
}

/// The ordered track list a filter selects, as indices into the [`Catalog`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub tracks: Vec<usize>,
    /// Consecutive runs of one album, as ranges of `tracks`. A flat view
    /// has one range per track.
    pub albums: Vec<Range<usize>>,
    /// `None` in album order.
    pub sort: Option<Sort>,
    /// Not grouped by album: a sorted view, or a playlist.
    pub flat: bool,
}

impl View {
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    fn flatten(&mut self) {
        self.albums = (0..self.tracks.len()).map(|i| i..i + 1).collect();
        self.flat = true;
    }
}

/// What the panes show for a [`BrowseState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browsed {
    pub filters: Vec<Filter>,
    /// Of `filters`: the selected value, or `All` when it isn't listed.
    pub selected_row: usize,
    pub view: View,
}

#[derive(Clone)]
pub struct Catalog {
    /// In album artist order: album artist key, album year (Unknown last),
    /// album title key, album, then album track order. Keys compare by
    /// [`ordered`] in `sort_order`.
    tracks: Vec<ListTrack>,
    sort_order: SortOrder,
    /// Per field, by discriminant: the keys of each track for
    /// [`KeyKind::Text`] fields, empty for the rest.
    text_keys: [Vec<String>; Field::ALL.len()],
    /// Title is a sort column but not a field.
    title_keys: Vec<String>,
    /// Albums with a track on a disc after the first.
    multi_disc: HashSet<i64>,
    /// Per order, by discriminant: [`Catalog::order_index`], built when first
    /// used. Shared, not `&mut`, so recording a play never copies the
    /// catalog that list models hold.
    orders: [RefCell<Option<Arc<Vec<usize>>>>; Order::ALL.len()],
    /// Plays recorded since the catalog was built, by track index. They win
    /// over the tracks' own `played_ns`, which keep the dates they were
    /// loaded with.
    played: RefCell<HashMap<usize, i64>>,
    by_id: HashMap<i64, usize>,
}

impl Catalog {
    /// `tracks` must be in [`crate::Library::track_list`] order.
    pub fn new(tracks: Vec<ListTrack>) -> Self {
        Self::with_sort_order(tracks, SortOrder::default())
    }

    /// [`Catalog::new`], listing albums, album artists, artists, and titles
    /// in `sort_order`.
    pub fn with_sort_order(mut tracks: Vec<ListTrack>, sort_order: SortOrder) -> Self {
        fn album(t: &ListTrack, order: SortOrder) -> impl Ord + '_ {
            (
                ordered(&t.album_artist_key, order),
                t.album_year.is_none(),
                t.album_year,
                ordered(&t.album_key, order),
                t.album_id,
            )
        }
        // Stable, so each album keeps its track order.
        tracks.sort_by(|a, b| album(a, sort_order).cmp(&album(b, sort_order)));
        let text_keys = Field::ALL.map(|field| match field.def().key {
            KeyKind::Text(text) => keys_of(tracks.iter().map(text)),
            KeyKind::Stored(_) | KeyKind::Album | KeyKind::AlbumYear => Vec::new(),
        });
        let title_keys = tracks.iter().map(|t| normalize::key(&t.title)).collect();
        let multi_disc = tracks
            .iter()
            .filter(|t| t.disc_no.is_some_and(|d| d > 1))
            .map(|t| t.album_id)
            .collect();
        let by_id = tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        Self {
            tracks,
            sort_order,
            text_keys,
            title_keys,
            multi_disc,
            orders: Default::default(),
            played: RefCell::default(),
            by_id,
        }
    }

    /// Records that playback of track `track_id` started at `at`, moving its
    /// album to the top of [`Grouping::RecentlyPlayed`].
    pub fn record_play(&self, track_id: i64, at: SystemTime) {
        let Some(&i) = self.by_id.get(&track_id) else {
            return;
        };
        self.played.borrow_mut().insert(i, unix_ns(at));
        for order in Order::ALL {
            if order.def().depends_on_played {
                self.orders[order as usize].take();
            }
        }
    }

    fn played_ns(&self, i: usize) -> Option<i64> {
        let recorded = self.played.borrow().get(&i).copied();
        recorded.or(self.tracks[i].played_ns)
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// The key of track `i` for `field`, which must be a [`KeyKind::Text`] field.
    fn text_key(&self, field: Field, i: usize) -> &str {
        &self.text_keys[field as usize][i]
    }

    pub fn track(&self, index: usize) -> Option<&ListTrack> {
        self.tracks.get(index)
    }

    pub fn by_id(&self, id: i64) -> Option<&ListTrack> {
        self.by_id.get(&id).and_then(|&i| self.tracks.get(i))
    }

    /// The [`Grouping::Album`] value that lists track `track_id`.
    pub fn album_of(&self, track_id: i64) -> Option<FilterValue> {
        self.by_id(track_id).map(|t| FilterValue::Album(t.album_id))
    }

    /// Whether album `album_id` has more than one disc, so its track numbers
    /// show the disc.
    pub fn is_multi_disc(&self, album_id: i64) -> bool {
        self.multi_disc.contains(&album_id)
    }

    /// The filter pane for `grouping`: `All` first, then every value that has
    /// tracks. Only tracks that pass `filter` count.
    pub fn filters(&self, grouping: Grouping, filter: &TrackFilter) -> Vec<Filter> {
        self.filters_in(self.order(grouping), grouping.field(), filter)
    }

    /// [`Catalog::filters`] to go with [`Catalog::newest_first`]: albums in
    /// the order it shows them, and years newest first. `All` stays first and
    /// Unknown last.
    pub fn filters_newest_first(&self, grouping: Grouping, filter: &TrackFilter) -> Vec<Filter> {
        let field = grouping.field();
        let def = field.def();
        // Only values in grouping order take their order from the tracks;
        // other values would only take their labels from a different first
        // track.
        let mut filters = if def.values == ValueOrder::ByGrouping {
            let view = self.view(grouping, filter);
            let order = self.newest_first(view, grouping).tracks.into_iter();
            self.filters_in(order, field, filter)
        } else {
            self.filters(grouping, filter)
        };
        if def.reversible
            && let Some(values) = filters.get_mut(1..)
        {
            values.sort_by(|a, b| {
                let unknown = a.value.is_unknown().cmp(&b.value.is_unknown());
                unknown.then_with(|| b.value.cmp(&a.value))
            });
        }
        filters
    }

    /// The filter pane for `field`'s values, taking albums in `order`.
    fn filters_in(
        &self,
        order: impl Iterator<Item = usize>,
        field: Field,
        filter: &TrackFilter,
    ) -> Vec<Filter> {
        let def = field.def();
        let mut all = 0;
        // Each value with the position of its first track.
        let mut values: HashMap<Key<'_>, (usize, Filter)> = HashMap::new();
        for (position, i) in order.enumerate() {
            if !self.passes(filter, i) {
                continue;
            }
            let track = &self.tracks[i];
            all += 1;
            for key in self.field_keys(field, i) {
                values
                    .entry(key)
                    .or_insert_with_key(|key| {
                        let filter = Filter {
                            value: key.to_value(),
                            field,
                            label: field.label(track),
                            detail: def.detail.map(|detail| detail(track)),
                            tracks: 0,
                        };
                        (position, filter)
                    })
                    .1
                    .tracks += 1;
            }
        }
        let mut values: Vec<(usize, Filter)> = values.into_values().collect();
        match def.values {
            ValueOrder::ByGrouping => values.sort_unstable_by_key(|(position, _)| *position),
            ValueOrder::ByValue => {
                values.sort_unstable_by(|(_, a), (_, b)| match (&a.value, &b.value) {
                    (FilterValue::Text(x), FilterValue::Text(y)) if def.ignores_articles => {
                        ordered(x, self.sort_order).cmp(&ordered(y, self.sort_order))
                    }
                    (x, y) => x.cmp(y),
                })
            }
        }
        let mut filters = Vec::with_capacity(values.len() + 1);
        filters.push(Filter::all(field, all));
        filters.extend(values.into_iter().map(|(_, filter)| filter));
        filters
    }

    /// The tracks that pass `filter`, in `grouping`'s order, grouped by album.
    pub fn view(&self, grouping: Grouping, filter: &TrackFilter) -> View {
        self.view_in(self.order(grouping), filter)
    }

    /// The tracks of `track_ids` that pass `filter`, in that order and with
    /// repeats, grouped into runs of one album. Ids not in the catalog are
    /// left out.
    pub fn playlist_view(&self, track_ids: &[i64], filter: &TrackFilter) -> View {
        let order = track_ids
            .iter()
            .filter_map(|id| self.by_id.get(id).copied());
        let mut view = self.view_in(order, filter);
        view.flatten();
        view
    }

    /// For each row of `view`, a [`Catalog::playlist_view`] of `track_ids`
    /// (sorted or not), the position in `track_ids` it shows. `None` only
    /// when `view` is of another list.
    pub fn playlist_positions(&self, view: &View, track_ids: &[i64]) -> Vec<Option<usize>> {
        // A playlist view, even sorted (the sort is stable), keeps a track's
        // repeats in playlist order, and shows all of them or none.
        let mut positions: HashMap<i64, Vec<usize>> = HashMap::new();
        for (position, &id) in track_ids.iter().enumerate() {
            positions.entry(id).or_default().push(position);
        }
        let mut seen: HashMap<i64, usize> = HashMap::new();
        view.tracks
            .iter()
            .map(|&i| {
                let id = self.tracks.get(i)?.id;
                let repeat = seen.entry(id).or_default();
                let position = positions.get(&id)?.get(*repeat).copied();
                *repeat += 1;
                position
            })
            .collect()
    }

    fn view_in(&self, order: impl Iterator<Item = usize>, filter: &TrackFilter) -> View {
        let mut view = View::default();
        for i in order {
            if !self.passes(filter, i) {
                continue;
            }
            let track = &self.tracks[i];
            let at = view.tracks.len();
            let same_album = view
                .tracks
                .last()
                .is_some_and(|&prev| self.tracks[prev].album_id == track.album_id);
            match view.albums.last_mut() {
                Some(album) if same_album => album.end = at + 1,
                _ => view.albums.push(at..at + 1),
            }
            view.tracks.push(i);
        }
        view
    }

    /// `view` reordered by `sort`. Ties keep `view`'s order.
    pub fn sorted(&self, mut view: View, sort: Sort) -> View {
        view.tracks
            .sort_by(|&a, &b| self.compare(sort.column, a, b, sort.descending));
        view.flatten();
        view.sort = Some(sort);
        view
    }

    /// `view`, in album order for `grouping`, with years descending: each
    /// album artist's albums newest first, or for [`Grouping::Year`] the
    /// newest year first. Unknown years stay last. Groupings ordered by date
    /// are returned unchanged.
    pub fn newest_first(&self, view: View, grouping: Grouping) -> View {
        let first = |album: &Range<usize>| &self.tracks[view.tracks[album.start]];
        let year = |album: &Range<usize>| {
            let year = first(album).album_year;
            (year.is_none(), Reverse(year))
        };
        let mut albums = view.albums.clone();
        match grouping.def().order.def().direction {
            // Stable, so the order within each year is kept.
            Direction::UserPicks { within } => {
                albums.sort_by_key(|album| {
                    (ordered(within(first(album)), self.sort_order), year(album))
                });
            }
            Direction::AlwaysNewestFirst => return view,
        }
        let mut newest = View::default();
        for album in albums {
            let at = newest.tracks.len();
            newest.tracks.extend_from_slice(&view.tracks[album]);
            newest.albums.push(at..newest.tracks.len());
        }
        newest
    }

    /// The filter pane and main pane for `state`, counting only tracks that
    /// pass `search`. A playlist not in `playlists` shows no tracks.
    pub fn browse(
        &self,
        state: &BrowseState,
        playlists: &[Playlist],
        search: &TrackFilter,
    ) -> Browsed {
        let grouping = match state.source {
            Source::Library(grouping) => grouping,
            Source::Playlist { .. } => {
                let state = BrowseState {
                    selected: FilterValue::All,
                    ..*state
                };
                let view = self.browsed_view(&state, playlists, search);
                // The field is unused: `All` has no value to label.
                let all = Filter::all(Grouping::default().field(), view.len());
                return Browsed {
                    filters: vec![all],
                    selected_row: 0,
                    view,
                };
            }
        };
        let filters = if state.album_descending {
            self.filters_newest_first(grouping, search)
        } else {
            self.filters(grouping, search)
        };
        let selected_row = filters
            .iter()
            .position(|f| f.value == state.selected)
            .unwrap_or(0);
        let selected = filters[selected_row].value.clone();
        let view = self.browsed_view(&BrowseState { selected, ..*state }, playlists, search);
        Browsed {
            filters,
            selected_row,
            view,
        }
    }

    /// [`Catalog::browse`]'s view, without the filter pane. Empty when
    /// `state.selected` no longer exists.
    pub fn browsed_view(
        &self,
        state: &BrowseState,
        playlists: &[Playlist],
        search: &TrackFilter,
    ) -> View {
        let view = match state.source {
            Source::Library(grouping) => {
                let selected = TrackFilter::Field(grouping.field(), state.selected.clone());
                self.view(grouping, &search.clone().and(selected))
            }
            Source::Playlist { id } => {
                let track_ids = playlists.iter().find(|p| Some(p.id) == id);
                let track_ids = track_ids.map_or(&[][..], |p| &p.track_ids);
                self.playlist_view(track_ids, search)
            }
        };
        match (state.sort, state.source) {
            (Some(sort), _) => self.sorted(view, sort),
            (None, Source::Library(grouping)) if state.album_descending => {
                self.newest_first(view, grouping)
            }
            (None, _) => view,
        }
    }

    fn order(&self, grouping: Grouping) -> Box<dyn Iterator<Item = usize> + '_> {
        let order = grouping.def().order;
        let index = {
            let mut cached = self.orders[order as usize].borrow_mut();
            if cached.is_none() {
                *cached = self.order_index(order.def().tracks).map(Arc::new);
            }
            cached.clone()
        };
        match index {
            None => Box::new(0..self.tracks.len()),
            Some(index) => Box::new((0..index.len()).map(move |k| index[k])),
        }
    }
    /// The keys track `i` is listed under for `field`. Always one for now; everything
    /// that matches tracks to values goes through here.
    fn field_keys(&self, field: Field, i: usize) -> impl Iterator<Item = Key<'_>> {
        let track = &self.tracks[i];
        std::iter::once(match field.def().key {
            KeyKind::Text(_) => Key::Text(self.text_key(field, i)),
            KeyKind::Stored(key) => Key::Text(key(track)),
            KeyKind::Album => Key::Album(track.album_id),
            KeyKind::AlbumYear => Key::Year(track.album_year),
        })
    }

    fn passes(&self, filter: &TrackFilter, i: usize) -> bool {
        match filter {
            TrackFilter::All => true,
            TrackFilter::Ids(ids) => ids.contains(&self.tracks[i].id),
            TrackFilter::Field(field, value) => value
                .key()
                .is_none_or(|wanted| self.field_keys(*field, i).any(|key| key == wanted)),
            TrackFilter::And(filters) => filters.iter().all(|filter| self.passes(filter, i)),
        }
    }

    /// Indices of the tracks in `order`; `None` for catalog order, which
    /// needs no index.
    fn order_index(&self, order: TrackOrder) -> Option<Vec<usize>> {
        let tracks = &self.tracks;
        match order {
            TrackOrder::Catalog => None,
            TrackOrder::StableBy(compare) => {
                let mut order: Vec<usize> = (0..tracks.len()).collect();
                order.sort_by(|&a, &b| compare(&tracks[a], &tracks[b]));
                Some(order)
            }
            TrackOrder::AlbumRecency(date) => Some(by_recency(tracks, |i| self.date(date, i))),
        }
    }

    fn date(&self, date: Date, i: usize) -> Option<i64> {
        match date {
            Date::Added => self.tracks[i].added_ns,
            Date::Played => self.played_ns(i),
        }
    }

    /// The order of tracks `a` and `b` by `column`. Track numbers sort by
    /// disc, then track. Tracks without a track number, an artist, a known
    /// length, or a known bit rate come last in both directions.
    fn compare(&self, column: SortColumn, a: usize, b: usize, descending: bool) -> Ordering {
        let (x, y) = (&self.tracks[a], &self.tracks[b]);
        match column {
            SortColumn::TrackNumber => missing_last(
                x.track_no.map(|no| (x.disc_no.unwrap_or(1), no)),
                y.track_no.map(|no| (y.disc_no.unwrap_or(1), no)),
                descending,
            ),
            SortColumn::Title => missing_last(
                Some(ordered(&self.title_keys[a], self.sort_order)),
                Some(ordered(&self.title_keys[b], self.sort_order)),
                descending,
            ),
            SortColumn::Artist => {
                let artist = |i| {
                    Some(self.text_key(Field::Artist, i))
                        .filter(|k| !k.is_empty())
                        .map(|k| ordered(k, self.sort_order))
                };
                missing_last(artist(a), artist(b), descending)
            }
            // lofty reports 0 when it can't read the length.
            SortColumn::Duration => missing_last(
                (x.duration_ms > 0).then_some(x.duration_ms),
                (y.duration_ms > 0).then_some(y.duration_ms),
                descending,
            ),
            SortColumn::FileType => missing_last(Some(&x.codec), Some(&y.codec), descending),
            SortColumn::BitRate => missing_last(x.bitrate_kbps, y.bitrate_kbps, descending),
        }
    }
}

/// How `key`, a [`normalize::key`], compares in `order`: by its
/// [`normalize::sort_key`], then by the whole key, so keys that differ only
/// by an article stay apart.
fn ordered(key: &str, order: SortOrder) -> (&str, &str) {
    (normalize::sort_key(key, order), key)
}

/// [`normalize::key`] of each of `texts`, computed once per distinct text:
/// tags such as artists repeat across many tracks.
fn keys_of<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut keys: HashMap<&str, String> = HashMap::new();
    texts
        .map(|text| {
            keys.entry(text)
                .or_insert_with(|| normalize::key(text))
                .clone()
        })
        .collect()
}

/// Indices of the tracks of albums with a `date`, newest album first. An
/// album's date is its newest track's, like its year is its max year. Ties
/// keep catalog order.
fn by_recency(tracks: &[ListTrack], date: impl Fn(usize) -> Option<i64>) -> Vec<usize> {
    let mut latest: HashMap<i64, i64> = HashMap::new();
    for (i, track) in tracks.iter().enumerate() {
        if let Some(date) = date(i) {
            latest
                .entry(track.album_id)
                .and_modify(|l| *l = (*l).max(date))
                .or_insert(date);
        }
    }
    let mut order: Vec<(Reverse<i64>, usize)> = tracks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Some((Reverse(*latest.get(&t.album_id)?), i)))
        .collect();
    // Albums are contiguous in catalog order, so they stay contiguous.
    order.sort_unstable();
    order.into_iter().map(|(_, i)| i).collect()
}

fn missing_last<T: Ord>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) if descending => y.cmp(&x),
        (Some(x), Some(y)) => x.cmp(&y),
        (x, y) => x.is_none().cmp(&y.is_none()),
    }
}

#[cfg(test)]
#[path = "../tests/browse/catalog_test.rs"]
mod tests;
