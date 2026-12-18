//! Grouping and filtering for the browser. Everything runs over the
//! in-memory track list, so switching views or filters never queries SQLite.
//!
//! [`field`], [`order`], [`grouping`], and [`sort`] only define what the
//! panes can show; [`catalog`] holds the tracks and builds the panes from
//! those definitions.

mod catalog;
mod field;
mod grouping;
mod order;
mod sort;

use serde::Serialize;
use serde::de::{DeserializeOwned, IntoDeserializer};

pub use self::catalog::{Browsed, Catalog, Filter, View};
pub use self::field::{Field, FilterValue, TrackFilter, file_type};
pub use self::grouping::{Grouping, Source};
pub use self::sort::{MenuChoice, Sort, SortColumn, menu_choice, sort_state};

/// The names unit variants serialize as.
fn serde_names<T: Serialize>(all: &[T]) -> Vec<String> {
    all.iter()
        .map(|value| {
            toml::Value::try_from(value)
                .ok()
                .and_then(|name| name.as_str().map(str::to_owned))
                .unwrap_or_default()
        })
        .collect()
}

fn from_serde_name<T: DeserializeOwned>(name: &str) -> Option<T> {
    T::deserialize(IntoDeserializer::<serde::de::value::Error>::into_deserializer(name)).ok()
}
