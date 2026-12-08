use super::*;

#[test]
fn an_error_reported_on_any_thread_reaches_every_error_listener() {
    let (tx, rx) = std::sync::mpsc::channel();
    for listener in 0..2 {
        let tx = tx.clone();
        // Other tests may report errors of their own meanwhile.
        subscribe_errors(move |message| {
            if message == "the disk is on fire" {
                let _ = tx.send(listener);
            }
        });
    }
    std::thread::spawn(|| report_error("the disk is on fire"))
        .join()
        .unwrap();
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [0, 1]);
}
