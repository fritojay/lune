use super::*;
use crate::services::library::Resolve;
use crate::test_util::TempDir;

#[test]
fn the_nearest_existing_directory_inside_a_folder_is_rescanned() {
    let dir = TempDir::new();
    dir.wav("music/Artist/1.wav");
    let music = dir.path().join("music");
    let resolve: Resolve = Arc::new(|folder: &Path| std::fs::canonicalize(folder));
    let existing_ancestor = |dir: &Path, folder: &Path| existing_ancestor(dir, folder, &resolve);
    assert_eq!(
        existing_ancestor(&music.join("Artist"), &music),
        Some(music.join("Artist"))
    );
    assert_eq!(
        existing_ancestor(&music.join("Artist/Gone/Deeper"), &music),
        Some(music.join("Artist"))
    );
    assert_eq!(
        existing_ancestor(&dir.path().join("elsewhere"), &music),
        None
    );
    // The folder itself is gone: nothing to scan, so its tracks stay.
    let gone = dir.path().join("unmounted");
    assert_eq!(existing_ancestor(&gone.join("x"), &gone), None);
}
