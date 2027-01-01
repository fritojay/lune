use std::collections::HashSet;
use std::ops::RangeInclusive;

use proptest::prelude::*;
use proptest::sample::select;
use rusqlite::Connection;

use super::*;
use crate::query::{search, search_ids, track_list};
use crate::tags::MoreValues;
use crate::tracks::{Touched, refresh_albums, upsert_track};
use crate::{NewTrack, TrackMeta};

const WORDS: [&str; 6] = ["rock", "rocket", "the", "strokes", "jazz", "blue"];
/// Codecs with the extensions they come in.
const FILE_TYPES: [(&str, &str); 4] = [
    ("mp3", "mp3"),
    ("flac", "flac"),
    ("aac", "m4a"),
    ("alac", "m4a"),
];
/// Terms without a letter or digit to search for.
const SYMBOLS: [&str; 4] = ["&", "-", "/", "artist:&"];
const YEARS: RangeInclusive<i32> = 1990..=1994;

#[derive(Debug, Clone)]
struct Tags {
    title: Vec<String>,
    artist: Vec<String>,
    album_artist: Vec<String>,
    album: Vec<String>,
    genre: Vec<String>,
    file_type: (&'static str, &'static str),
    year: Option<i32>,
}

impl Tags {
    fn meta(&self) -> TrackMeta {
        let first = |values: &[String]| values.first().cloned();
        let more = |values: &[String]| (values.len() > 1).then(|| values[1..].join("; "));
        TrackMeta {
            title: first(&self.title),
            artist: first(&self.artist),
            album_artist: first(&self.album_artist),
            album: first(&self.album),
            genre: first(&self.genre),
            more: MoreValues {
                artists: more(&self.artist),
                album_artists: more(&self.album_artist),
                genres: more(&self.genre),
            },
            year: self.year,
            codec: self.file_type.0.to_owned(),
            ..Default::default()
        }
    }

    fn column(&self, name: &str) -> &[String] {
        match name {
            "title" => &self.title,
            "artist" => &self.artist,
            "album_artist" if self.album_artist.is_empty() => {
                &self.artist[..self.artist.len().min(1)]
            }
            "album_artist" => &self.album_artist,
            "album" => &self.album,
            "genre" => &self.genre,
            _ => panic!("no column {name}"),
        }
    }

    fn has_phrase(&self, column: &str, phrase: &str) -> bool {
        let text = self.column(column).join(" ");
        format!(" {text}").contains(&format!(" {phrase}"))
    }
}

#[derive(Debug, Clone)]
enum Term {
    Word(&'static str),
    Symbol(&'static str),
    Field(&'static str, SearchFieldValue),
}

#[derive(Debug, Clone)]
enum SearchFieldValue {
    Empty,
    Phrase(&'static str, String),
    FileType(&'static str),
    Years(Option<i32>, Option<i32>),
    Year(i32),
}

impl Term {
    fn text(&self) -> String {
        let bound = |year: &Option<i32>| year.map(|y| y.to_string()).unwrap_or_default();
        match self {
            Self::Word(text) | Self::Symbol(text) => (*text).to_owned(),
            Self::Field(name, value) => match value {
                SearchFieldValue::Empty => format!("{name}:"),
                SearchFieldValue::Phrase(_, text) if text.contains(' ') => {
                    format!("{name}:\"{text}\"")
                }
                SearchFieldValue::Phrase(_, text) => format!("{name}:{text}"),
                SearchFieldValue::FileType(text) => format!("{name}:{text}"),
                SearchFieldValue::Years(from, to) => {
                    format!("{name}:{}-{}", bound(from), bound(to))
                }
                SearchFieldValue::Year(year) => format!("{name}:{year}"),
            },
        }
    }

    fn matches(&self, tags: &Tags, album_year: Option<i32>) -> bool {
        match self {
            Self::Word(word) => ["title", "artist", "album_artist", "album"]
                .iter()
                .any(|column| tags.has_phrase(column, word)),
            Self::Symbol(_) => true,
            Self::Field(_, value) => match value {
                SearchFieldValue::Empty => true,
                SearchFieldValue::Phrase(column, text) => tags.has_phrase(column, text),
                SearchFieldValue::FileType(text) => {
                    let (codec, extension) = tags.file_type;
                    [codec, extension].contains(&text.to_lowercase().as_str())
                }
                SearchFieldValue::Years(from, to) => album_year
                    .is_some_and(|y| from.is_none_or(|f| f <= y) && to.is_none_or(|t| y <= t)),
                SearchFieldValue::Year(year) => album_year == Some(*year),
            },
        }
    }
}

/// Symbols are ignored beside other text, but match nothing without any.
fn only_symbols_as_text(terms: &[Term]) -> bool {
    let has_words = |term: &Term| {
        matches!(
            term,
            Term::Word(_) | Term::Field(_, SearchFieldValue::Phrase(..))
        )
    };
    terms.iter().any(|term| matches!(term, Term::Symbol(_))) && !terms.iter().any(has_words)
}

fn arb_values(max: usize) -> impl Strategy<Value = Vec<String>> {
    let value = prop::collection::vec(select(&WORDS[..]), 1..3).prop_map(|words| words.join(" "));
    prop::collection::vec(value, 0..=max)
}

fn arb_tags() -> impl Strategy<Value = Tags> {
    (
        arb_values(1),
        arb_values(3),
        arb_values(3),
        arb_values(1),
        arb_values(3),
        select(&FILE_TYPES[..]),
        prop::option::of(YEARS),
    )
        .prop_map(
            |(title, artist, album_artist, album, genre, file_type, year)| Tags {
                title,
                artist,
                album_artist,
                album,
                genre,
                file_type,
                year,
            },
        )
}

fn arb_term() -> impl Strategy<Value = Term> {
    let field = select(&FIELDS[..]).prop_flat_map(|(name, field)| {
        let value = match field {
            SearchField::Text(column) => prop::collection::vec(select(&WORDS[..]), 1..3)
                .prop_map(move |words| SearchFieldValue::Phrase(column, words.join(" ")))
                .boxed(),
            SearchField::FileType => select(&["mp3", "FLAC", "aac", "m4a", "_p3", "%"][..])
                .prop_map(SearchFieldValue::FileType)
                .boxed(),
            SearchField::Year => prop_oneof![
                YEARS.prop_map(SearchFieldValue::Year),
                (prop::option::of(YEARS), prop::option::of(YEARS))
                    .prop_filter("a range has a bound", |(from, to)| {
                        from.is_some() || to.is_some()
                    })
                    .prop_map(|(from, to)| SearchFieldValue::Years(from, to)),
            ]
            .boxed(),
        };
        prop_oneof![1 => Just(SearchFieldValue::Empty), 9 => value]
            .prop_map(move |value| Term::Field(name, value))
    });
    prop_oneof![
        3 => select(&WORDS[..]).prop_map(Term::Word),
        1 => select(&SYMBOLS[..]).prop_map(Term::Symbol),
        3 => field,
    ]
}

fn library(tracks: &[Tags]) -> Connection {
    let mut conn = crate::db::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    let mut touched = Touched::default();
    for (i, tags) in tracks.iter().enumerate() {
        let track = NewTrack {
            path: format!("{i}.{}", tags.file_type.1),
            modified: None,
            size: 0,
            added: None,
            meta: tags.meta(),
        };
        upsert_track(&tx, &track.into(), &mut touched).unwrap();
    }
    refresh_albums(&tx, &touched).unwrap();
    tx.commit().unwrap();
    conn
}

proptest! {
    #[test]
    fn a_search_finds_exactly_the_tracks_every_term_matches(
        tracks in prop::collection::vec(arb_tags(), 0..8),
        terms in prop::collection::vec(arb_term(), 1..4),
    ) {
        let conn = library(&tracks);
        let text = terms.iter().map(Term::text).collect::<Vec<_>>().join(" ");
        let expected: HashSet<i64> = track_list(&conn)
            .unwrap()
            .iter()
            .filter(|t| {
                let index: usize = t.path.file_stem().unwrap().to_str().unwrap().parse().unwrap();
                !only_symbols_as_text(&terms)
                    && terms.iter().all(|term| term.matches(&tracks[index], t.album_year))
            })
            .map(|t| t.id)
            .collect();
        prop_assert_eq!(&search_ids(&conn, &text).unwrap(), &expected, "{}", text);
        let listed: HashSet<i64> = search(&conn, &text, 100).unwrap().iter().map(|t| t.id).collect();
        prop_assert_eq!(listed, expected, "{}", text);
    }
}

/// Text full of FTS5 and field syntax: operators, quotes, columns, and prefixes.
fn arb_search_text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        select(
            &[
                "OR", "AND", "NOT", "NEAR(", ")", "-", "*", "\"", "^", "{", ":", " "
            ][..]
        )
        .prop_map(str::to_owned),
        select(&FIELDS[..]).prop_map(|(name, _)| format!("{name}:")),
        any::<String>(),
    ];
    prop::collection::vec(piece, 0..6).prop_map(|pieces| pieces.concat())
}

proptest! {
    #[test]
    fn any_text_is_a_valid_search(text in arb_search_text()) {
        let conn = crate::db::open_in_memory().unwrap();
        prop_assert!(search(&conn, &text, 10).is_ok());
        prop_assert!(search_ids(&conn, &text).is_ok());
    }
}

#[test]
fn text_is_split_into_terms() {
    let plain = |word: &str| format!("{PLAIN_COLUMNS} : \"{word}\"*");
    for (text, fts) in [
        ("abbey road", vec![plain("abbey"), plain("road")]),
        ("\"abbey road\"", vec![plain("abbey"), plain("road")]),
        (
            "a OR NEAR(c)",
            vec![plain("a"), plain("OR"), plain("NEAR(c)")],
        ),
        ("foo:bar", vec![plain("foo:bar")]),
        ("year:abc", vec![plain("year:abc")]),
        ("year:-", vec![plain("year:-")]),
        (
            "ARTIST:the strokes",
            vec!["artist : \"the\"*".to_owned(), plain("strokes")],
        ),
        (
            "artist:\"the strokes",
            vec!["artist : \"the strokes\"*".to_owned()],
        ),
    ] {
        let query = SearchQuery::parse(text).unwrap();
        assert_eq!(query.fts, fts, "{text}");
        assert!(query.conditions.is_empty(), "{text}");
    }
    for text in ["", "  ", "\"\""] {
        assert_eq!(SearchQuery::parse(text), None, "{text}");
    }
}
