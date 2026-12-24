use super::*;

#[test]
fn an_error_reported_on_any_thread_reaches_the_listener() {
    let (tx, rx) = std::sync::mpsc::channel();
    let errors = Errors::default();
    errors.report("before anyone listens");
    let tx = std::sync::Mutex::new(tx);
    errors.listen(move |message| {
        let _ = tx.lock().unwrap().send(message.to_owned());
    });
    let worker = errors.clone();
    std::thread::spawn(move || worker.report("the disk is on fire"))
        .join()
        .unwrap();
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["the disk is on fire"]);
}
