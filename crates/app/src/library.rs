//! Adding a folder to the library.

use std::path::PathBuf;

use gpui::{App, PathPromptOptions, Window};

use crate::lune::LuneEntity;

/// Asks for a folder, then adds it to the library.
pub fn add_folder(lune: LuneEntity, window: &mut Window, cx: &mut App) {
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
                cx.update(|_, cx| lune.read(cx).collection().add_folder(folder))
                    .ok();
            }
        })
        .detach();
}
