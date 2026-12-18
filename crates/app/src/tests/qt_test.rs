use std::path::PathBuf;

use super::*;

#[test]
fn a_cover_url_names_the_local_file() {
    let path = std::env::temp_dir().join("thumbnails").join("a b#1.jpg");
    let url = file_url(&path).unwrap();
    assert_eq!(url.scheme().map(|s| s.to_string()).as_deref(), Some("file"));
    let local = url.to_local_file().unwrap().to_string();
    assert_eq!(PathBuf::from(local), path);
}
