use super::*;

fn resolved(folder: &str, host: Option<&str>, readable: bool) -> Resolved {
    resolve_with(
        PathBuf::from(folder),
        |id| {
            assert_eq!(id, "ab12");
            host.map(PathBuf::from)
        },
        |_| readable,
    )
}

#[test]
fn a_folder_outside_the_document_portal_is_kept_without_asking_it() {
    for folder in [
        "/home/me/Music",
        "/run/media/me/Disk",
        "/run/user/1000/doc",
        "/run/user/1000/doc/ab12",
        "/run/user/1000/gvfs/ab12/Music",
        "run/user/1000/doc/ab12/Music",
    ] {
        let resolved = resolve_with(
            PathBuf::from(folder),
            |_| panic!("asked the portal about {folder}"),
            |_| panic!("checked {folder}"),
        );
        assert_eq!(resolved, Resolved::Real(PathBuf::from(folder)));
    }
}

#[test]
fn a_document_portal_folder_becomes_its_real_path_when_the_sandbox_reads_it() {
    assert_eq!(
        resolved(
            "/run/user/1000/doc/ab12/Music",
            Some("/home/me/Music"),
            true
        ),
        Resolved::Real(PathBuf::from("/home/me/Music"))
    );
    assert_eq!(
        resolved(
            "/run/user/1000/doc/ab12/Music/Jazz/Live",
            Some("/home/me/Music"),
            true
        ),
        Resolved::Real(PathBuf::from("/home/me/Music/Jazz/Live"))
    );
}

#[test]
fn a_document_portal_folder_stays_unwatched_when_its_real_path_is_out_of_reach() {
    let folder = "/run/user/1000/doc/ab12/Music";
    let unwatched = Resolved::Unwatched(PathBuf::from(folder));
    assert_eq!(resolved(folder, Some("/home/me/Music"), false), unwatched);
    assert_eq!(resolved(folder, None, true), unwatched);
}
