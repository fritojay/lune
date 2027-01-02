//! What the search field accepts: words, which match a track's title, artist,
//! album artist or album, and `field:value` terms, such as `artist:"the strokes"`,
//! `file_type:flac` or `year:1990-1999`. Every term must match.

use rusqlite::types::Value;

#[derive(Debug, Clone, Copy)]
enum SearchField {
    /// A column of `tracks_fts`.
    Text(&'static str),
    FileType,
    Year,
}

const FIELDS: [(&str, SearchField); 9] = [
    ("title", SearchField::Text("title")),
    ("artist", SearchField::Text("artist")),
    ("album_artist", SearchField::Text("album_artist")),
    ("albumartist", SearchField::Text("album_artist")),
    ("album", SearchField::Text("album")),
    ("genre", SearchField::Text("genre")),
    ("file_type", SearchField::FileType),
    ("filetype", SearchField::FileType),
    ("year", SearchField::Year),
];

const PLAIN_COLUMNS: &str = "{title artist album_artist album}";

#[derive(Debug, Default, PartialEq)]
pub(crate) struct SearchQuery {
    fts: Vec<String>,
    conditions: Vec<&'static str>,
    values: Vec<Value>,
}

impl SearchQuery {
    /// `None` without any terms. A field still without a value, as while
    /// typing one, matches every track.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut query = Self::default();
        let mut found = false;
        let mut rest = text.trim_start();
        while !rest.is_empty() {
            if let Some(after) = query.add_field(rest) {
                found = true;
                rest = after;
            } else {
                let (word, after) = split_word(rest);
                found |= query.add_phrase(PLAIN_COLUMNS, word);
                rest = after;
            }
            rest = rest.trim_start();
        }
        found.then_some(query)
    }

    /// The `FROM` and `WHERE` clauses, with `tracks` as `t` and `albums` as
    /// `a`, the values of their parameters, and the order of relevance.
    pub(crate) fn into_sql(self) -> (String, Vec<Value>, &'static str) {
        let mut from = "FROM tracks t JOIN albums a ON a.id = t.album_id".to_owned();
        let mut conditions = vec!["t.missing_ns IS NULL"];
        let mut values = Vec::new();
        let mut order = "t.id";
        if !self.fts.is_empty() {
            from.push_str(" JOIN tracks_fts f ON f.rowid = t.id");
            conditions.push("tracks_fts MATCH ?");
            // FTS5 skips a term without a letter or digit, such as `&`, only
            // when no explicit AND joins it.
            values.push(Value::from(self.fts.join(" ")));
            order = "f.rank";
        }
        conditions.extend(self.conditions);
        values.extend(self.values);
        let sql = format!("{from} WHERE {}", conditions.join(" AND "));
        (sql, values, order)
    }

    /// Adds the `field:value` term `text` starts with and returns what
    /// follows it, or `None` if it starts with a plain word.
    fn add_field<'a>(&mut self, text: &'a str) -> Option<&'a str> {
        let (name, rest) = text.split_once(':')?;
        let (_, field) = FIELDS
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))?;
        let (value, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => split_word(rest),
        };
        let value = value.trim();
        if value.is_empty() {
            return Some(after);
        }
        match field {
            SearchField::Text(column) => {
                self.add_phrase(column, value);
            }
            SearchField::FileType => {
                self.conditions
                    .push(r"(t.codec = ? OR t.path LIKE ? ESCAPE '\')");
                self.values.push(value.to_lowercase().into());
                self.values.push(format!("%.{}", escape_like(value)).into());
            }
            SearchField::Year => {
                let (from, to) = year_range(value)?;
                self.conditions.push("a.year_max BETWEEN ? AND ?");
                self.values.extend([from.into(), to.into()]);
            }
        }
        Some(after)
    }

    /// Quoted, so FTS5 syntax in `text` is treated as text. Returns whether
    /// there was anything to add.
    fn add_phrase(&mut self, columns: &str, text: &str) -> bool {
        let text = text.replace('"', "");
        if text.is_empty() {
            return false;
        }
        self.fts.push(format!("{columns} : \"{text}\"*"));
        true
    }
}

fn split_word(text: &str) -> (&str, &str) {
    text.split_once(char::is_whitespace).unwrap_or((text, ""))
}

fn escape_like(text: &str) -> String {
    text.replace('\\', r"\\")
        .replace('%', r"\%")
        .replace('_', r"\_")
}

/// `1994`, `1990-1999`, `1990-` or `-1999`, as the first and last year.
fn year_range(text: &str) -> Option<(i32, i32)> {
    let Some((from, to)) = text.split_once('-') else {
        let year = text.parse().ok()?;
        return Some((year, year));
    };
    let bound = |text: &str, open| match text {
        "" => Some(open),
        year => year.parse().ok(),
    };
    (text != "-").then_some(())?;
    Some((bound(from, i32::MIN)?, bound(to, i32::MAX)?))
}

#[cfg(test)]
#[path = "tests/search_test.rs"]
mod tests;
