use super::*;

#[cfg(unix)]
#[test]
fn the_prefix_range_covers_exactly_the_paths_under_a_root() {
    assert_eq!(
        path_prefix_range("/music"),
        ("/music/".to_owned(), "/music0".to_owned())
    );
    assert_eq!(
        path_prefix_range("/music/"),
        ("/music/".to_owned(), "/music0".to_owned())
    );
    assert_eq!(path_prefix_range("/"), ("/".to_owned(), "0".to_owned()));
}

#[cfg(windows)]
#[test]
fn the_prefix_range_covers_exactly_the_paths_under_a_root() {
    assert_eq!(
        path_prefix_range(r"\\?\C:\music"),
        (r"\\?\C:\music\".to_owned(), r"\\?\C:\music]".to_owned())
    );
    assert_eq!(
        path_prefix_range(r"\\?\C:\music\"),
        (r"\\?\C:\music\".to_owned(), r"\\?\C:\music]".to_owned())
    );
}
