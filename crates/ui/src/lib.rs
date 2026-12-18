//! What the desktop UI shows and does, with no UI toolkit in it: each UI
//! crate (the Qt one, `lune-app`) only draws this and forwards input to it.

pub mod config;
pub mod logging;
pub mod platform;
pub mod services;
pub mod state;
#[cfg(any(test, feature = "test-util"))]
#[path = "tests/test_util.rs"]
pub mod test_util;

pub use config::config;
