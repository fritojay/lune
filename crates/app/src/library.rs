//! The library's folders, scans, and errors, as an
//! entity: the window shows its errors, the track pane its scan's progress.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, Context, Entity, PathPromptOptions, Window};

use lune_ui::services::session::QueueManager;
use lune_ui::state::library::Library;

use crate::ui_thread::GpuiThread;

pub struct LibraryState {
    pub library: Library,
}

impl LibraryState {
    /// Loads the library, and follows its scans from now on.
    pub fn new(queue: Rc<QueueManager>, cx: &mut Context<Self>) -> Self {
        let mut library = Library::new(queue);
        library.init(
            GpuiThread::new(cx),
            |state: &mut Self, update| state.library.apply(update),
            |state: &mut Self, message| state.library.set_error(message),
        );
        Self { library }
    }
}

/// Asks for a folder, then adds it to the library.
pub fn add_folder(library: Entity<LibraryState>, window: &mut Window, cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Add Folder".into()),
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let folder: Option<PathBuf> = paths.into_iter().next();
            if let Some(folder) = folder {
                cx.update(|_, cx| library.read(cx).library.add_folder(folder))
                    .ok();
            }
        })
        .detach();
}
