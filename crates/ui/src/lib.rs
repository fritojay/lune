//! What the desktop UI shows and does, with no UI toolkit in it: the UI
//! crate (`lune-app`) only draws this and forwards input to it.

pub mod config;
pub mod logging;
pub mod platform;
pub mod services;
pub mod state;
#[cfg(test)]
#[path = "tests/test_util.rs"]
mod test_util;

pub use config::config;
