use clap::CommandFactory;
use proptest::prelude::*;

use super::*;

fn args(words: &[&str]) -> Result<Args, clap::Error> {
    Args::try_parse_from(std::iter::once("lune").chain(words.iter().copied()))
}

fn env(runtime_dir: Option<&str>, flatpak_id: Option<&str>) -> Env {
    Env {
        runtime_dir: runtime_dir.map(PathBuf::from),
        flatpak_id: flatpak_id.map(str::to_owned),
        activation_token: "token".to_owned(),
        in_flatpak: true,
    }
}

#[test]
fn the_environment_carries_over_into_the_config() {
    let config = config_from(args(&[]).unwrap(), env(None, None), Instant::now()).unwrap();
    assert_eq!(config.activation_token, "token");
    assert!(config.in_flatpak);
}

/// On Linux the socket is in the runtime folder, or the Flatpak's folder in
/// it; elsewhere, and without a usable runtime folder, it's the bare name.
#[test]
fn the_instance_socket_is_in_the_runtime_folder_on_linux() {
    let db = Path::new("/music/library.sqlite3");
    let name = lune_core::instance_name(db);
    let run = Some("/run/user/1000");
    for (runtime_dir, flatpak_id, linux) in [
        (run, None, format!("/run/user/1000/{name}")),
        (run, Some(""), format!("/run/user/1000/{name}")),
        (
            run,
            Some("io.github.fritojay.Lune"),
            format!("/run/user/1000/app/io.github.fritojay.Lune/{name}"),
        ),
        (None, None, name.clone()),
        (Some("relative"), None, name.clone()),
    ] {
        let expected = if cfg!(target_os = "linux") {
            &linux
        } else {
            &name
        };
        assert_eq!(
            &instance_address(db, &env(runtime_dir, flatpak_id)),
            expected,
            "{runtime_dir:?} {flatpak_id:?}"
        );
    }
}

#[test]
fn each_library_has_its_own_thumbnails() {
    let config = |words: &[&str]| {
        config_from(args(words).unwrap(), env(None, None), Instant::now()).unwrap()
    };
    let default = config(&[]);
    let scratch = config(&["--db", "/tmp/lune-scratch.sqlite3"]);
    assert_eq!(
        scratch.thumbnail_dir,
        PathBuf::from("/tmp/lune-scratch.sqlite3.thumbnails")
    );
    assert_ne!(default.thumbnail_dir, scratch.thumbnail_dir);
}

#[test]
fn the_command_definition_is_valid() {
    Args::command().debug_assert();
}

#[test]
fn a_missing_path_an_unknown_option_or_a_stray_value_is_an_error() {
    for words in [
        &["--db"][..],
        &["--config"],
        &["--fullscreen"],
        &["song.flac"],
        &["--bench=yes"],
    ] {
        assert!(args(words).is_err(), "{words:?}");
    }
}

proptest! {
    #[test]
    fn db_config_and_bench_are_read_in_any_order_and_either_form(
        db in prop::option::of("/[a-z ]{1,8}\\.db"),
        config in prop::option::of("/[a-z ]{1,8}\\.toml"),
        bench: bool,
        joined: [bool; 2],
        order in Just(vec![0, 1, 2]).prop_shuffle(),
    ) {
        let option = |name: &str, value: &Option<String>, joined: bool| match value {
            None => vec![],
            Some(value) if joined => vec![format!("--{name}={value}")],
            Some(value) => vec![format!("--{name}"), value.clone()],
        };
        let groups = [
            option("db", &db, joined[0]),
            option("config", &config, joined[1]),
            if bench { vec!["--bench".to_owned()] } else { vec![] },
        ];
        let words: Vec<&str> = order.iter().flat_map(|&i| &groups[i]).map(String::as_str).collect();
        prop_assert_eq!(
            args(&words).unwrap(),
            Args {
                db_path: db.map(PathBuf::from),
                config_path: config.map(PathBuf::from),
                bench,
            }
        );
    }
}
