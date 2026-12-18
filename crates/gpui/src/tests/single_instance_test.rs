use super::*;

#[test]
fn a_message_carries_a_token_only_when_it_is_one_line() {
    assert_eq!(message(""), "raise\n\n");
    assert_eq!(message("abc"), "raise\ntoken=abc\n\n");
    assert_eq!(message("a\nb"), "raise\n\n");
}

#[test]
fn a_running_app_answers_and_passes_on_the_token() {
    let dir = std::env::temp_dir().join(format!("lune-gpui-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let address = dir.join("instance").to_str().unwrap().to_owned();
    let listener = ListenerOptions::new()
        .name(name(&address).unwrap())
        .create_sync()
        .unwrap();
    let server = thread::spawn(move || read_request(listener.accept().unwrap()).unwrap());
    assert!(bring_running_forward(&address, "abc"));
    assert_eq!(server.join().unwrap(), "abc");
    #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn nothing_listening_is_not_heard() {
    let address = std::env::temp_dir()
        .join(format!("lune-gpui-none-{}", std::process::id()))
        .to_str()
        .unwrap()
        .to_owned();
    assert!(!bring_running_forward(&address, ""));
}
