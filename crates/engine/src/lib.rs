//! This crate must stay free of UI toolkit types and platform-specific (`std::os::*`) APIs.

mod decode;
mod error;
mod output;
mod player;
mod queue;
#[cfg(test)]
#[path = "tests/test_util.rs"]
mod test_util;
mod timeline;
mod units;

pub use error::{EngineError, Result};
pub use output::{OutputDevice, OutputKind, output_devices};
pub use player::{PlaybackState, Player, PlayerConfig, Status};
pub use queue::{EntryId, Event, PlayId, QueueEntry, Upcoming};
