use super::*;

#[test]
fn a_message_carries_a_token_only_when_it_is_one_line() {
    assert_eq!(message(""), "raise\n\n");
    assert_eq!(message("abc"), "raise\ntoken=abc\n\n");
    assert_eq!(message("a\nb"), "raise\n\n");
}

#[test]
fn a_running_app_answers_and_passes_on_the_token() {
    // A bare name, as the app gives on Windows: a pipe name can't hold a path.
    let address = format!("lune-app-test-{}", std::process::id());
    let listener = ListenerOptions::new()
        .name(name(&address).unwrap())
        .create_sync()
        .unwrap();
    let server = thread::spawn(move || read_request(listener.accept().unwrap()).unwrap());
    assert!(bring_running_forward(&address, "abc"));
    assert_eq!(server.join().unwrap(), "abc");
}

#[test]
fn nothing_listening_is_not_heard() {
    let address = std::env::temp_dir()
        .join(format!("lune-app-none-{}", std::process::id()))
        .to_str()
        .unwrap()
        .to_owned();
    assert!(!bring_running_forward(&address, ""));
}

#[test]
fn an_app_that_never_answers_is_not_heard() {
    let address = format!("lune-app-silent-{}", std::process::id());
    let listener = ListenerOptions::new()
        .name(name(&address).unwrap())
        .create_sync()
        .unwrap();
    assert!(!bring_running_forward(&address, ""));
    drop(listener);
}
