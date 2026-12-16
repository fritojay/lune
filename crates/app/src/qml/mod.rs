//! Raw CXX-Qt bridges to the C++ helpers Rust calls, one per file, for what
//! Qt Bridge doesn't offer. The QML objects themselves are Qt Bridge
//! `#[qobject]`s, in [`crate::api`] and [`crate::models`]. The code behind
//! each bridge is in [`crate::platform`].

pub mod clipboard;
pub mod color_scheme;
pub mod desktop_entry;
pub mod logging;
pub mod single_instance;
