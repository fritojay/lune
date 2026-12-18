use super::*;

#[test]
fn transport_events_map_to_commands() {
    assert_eq!(
        command_for(MediaControlEvent::Play),
        Some(MediaCommand::Play)
    );
    assert_eq!(
        command_for(MediaControlEvent::Pause),
        Some(MediaCommand::Pause)
    );
    assert_eq!(
        command_for(MediaControlEvent::Toggle),
        Some(MediaCommand::Toggle)
    );
    assert_eq!(
        command_for(MediaControlEvent::Next),
        Some(MediaCommand::Next)
    );
    assert_eq!(
        command_for(MediaControlEvent::Previous),
        Some(MediaCommand::Previous)
    );
    assert_eq!(
        command_for(MediaControlEvent::Stop),
        Some(MediaCommand::Stop)
    );
}

#[test]
fn seeks_become_signed_offsets_or_absolute_positions() {
    assert_eq!(
        command_for(MediaControlEvent::Seek(SeekDirection::Backward)),
        Some(MediaCommand::SeekBy(-5.0))
    );
    assert_eq!(
        command_for(MediaControlEvent::FastForward),
        Some(MediaCommand::SeekBy(5.0))
    );
    assert_eq!(
        command_for(MediaControlEvent::Rewind),
        Some(MediaCommand::SeekBy(-5.0))
    );
    assert_eq!(
        command_for(MediaControlEvent::SeekBy(
            SeekDirection::Forward,
            Duration::from_millis(1500)
        )),
        Some(MediaCommand::SeekBy(1.5))
    );
    assert_eq!(
        command_for(MediaControlEvent::SetPosition(MediaPosition(
            Duration::from_secs(42)
        ))),
        Some(MediaCommand::Seek(Duration::from_secs(42)))
    );
}

#[test]
fn volume_is_clamped_and_nonsense_is_ignored() {
    assert_eq!(
        command_for(MediaControlEvent::SetVolume(1.7)),
        Some(MediaCommand::SetVolume(1.0))
    );
    assert_eq!(
        command_for(MediaControlEvent::SetVolume(-1.0)),
        Some(MediaCommand::SetVolume(0.0))
    );
    assert_eq!(command_for(MediaControlEvent::SetVolume(f64::NAN)), None);
}

#[test]
fn shuffle_and_repeat_requests_map_to_the_players_modes() {
    for on in [false, true] {
        assert_eq!(
            command_for(MediaControlEvent::SetShuffle(on)),
            Some(MediaCommand::SetShuffle(on))
        );
    }
    for (requested, repeat) in [
        (souvlaki::Repeat::None, Repeat::Off),
        (souvlaki::Repeat::Playlist, Repeat::All),
        (souvlaki::Repeat::Track, Repeat::One),
    ] {
        assert_eq!(
            command_for(MediaControlEvent::SetRepeat(requested)),
            Some(MediaCommand::SetRepeat(repeat))
        );
    }
}

#[test]
fn events_the_player_does_not_support_are_ignored() {
    assert_eq!(command_for(MediaControlEvent::Raise), None);
    assert_eq!(command_for(MediaControlEvent::Quit), None);
    assert_eq!(
        command_for(MediaControlEvent::OpenUri("file:///x.mp3".into())),
        None
    );
}

#[cfg(target_os = "linux")]
#[test]
fn covers_are_percent_encoded_uris() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    for (path, expected) in [
        (
            &b"/home/u/.cache/lune/thumbnails/ab-320.jpg"[..],
            "file:///home/u/.cache/lune/thumbnails/ab-320.jpg",
        ),
        (
            "/home/Zoë Smith/c#/100%.jpg".as_bytes(),
            "file:///home/Zo%C3%AB%20Smith/c%23/100%25.jpg",
        ),
        (b"/home/\xff/a.jpg", "file:///home/%FF/a.jpg"),
    ] {
        let Cover::Url(url) = cover(Path::new(OsStr::from_bytes(path)));
        assert_eq!(url, expected);
    }
}

#[cfg(not(target_os = "linux"))]
#[test]
fn covers_are_plain_paths() {
    let path = Path::new("/home/Zoë Smith/c#/100%.jpg");
    assert!(matches!(cover(path), Cover::LocalFile(file) if file == path));
}
