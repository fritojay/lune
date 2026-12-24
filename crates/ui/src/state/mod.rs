//! The parts of [`Lune`](crate::lune::Lune) (the player, the browser, the
//! collection and the preferences), and the lists the views make from what
//! they hold. Parts don't change one another: `Lune` connects them.

pub mod album_grid;
pub mod albums;
pub mod browser;
pub mod collection;
pub mod columns;
pub mod left_out;
pub mod missing;
pub mod player;
pub mod playlists;
pub mod preferences;
pub mod properties;
pub mod queue;
pub mod sort_menu;
pub mod sources;
pub mod track_selection;
pub mod window_layout;
