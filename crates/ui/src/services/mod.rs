//! Plain Rust behind the parts of the UI: the library thread, the handles
//! the parts share, and helpers. Nothing here depends on the UI toolkit.

pub mod changes;
pub mod covers;
pub mod errors;
pub mod format;
pub mod library;
pub mod saves;
pub mod selection;
pub mod settings;
pub mod ticker;
pub mod ui_thread;
pub mod uri;

use std::sync::Arc;

use self::changes::Changes;
use self::covers::Covers;
use self::errors::Errors;
use self::library::connections::Connections;
use self::saves::Saves;
use crate::config::Config;

/// The handles the parts share, made once by [`Lune`](crate::lune::Lune).
#[derive(Clone)]
pub struct Services {
    pub changes: Changes,
    pub errors: Errors,
    pub saves: Saves,
    pub connections: Connections,
    pub covers: Arc<Covers>,
}

impl Services {
    pub fn new(config: &Config) -> Self {
        let errors = Errors::default();
        let connections = Connections::new(&config.db_path, errors.clone());
        Self {
            changes: Changes::default(),
            saves: Saves::default(),
            covers: Covers::of_library(connections.clone(), config.thumbnail_dir.clone()),
            connections,
            errors,
        }
    }
}
