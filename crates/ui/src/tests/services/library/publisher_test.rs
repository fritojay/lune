use std::sync::mpsc::{self, Receiver};

use lune_core::LeftOutReason;

use super::*;

fn publisher(delay: Duration) -> (Publisher, Receiver<Update>) {
    let (tx, updates) = mpsc::channel();
    let notify = Arc::new(move |update| {
        let _ = tx.send(update);
    });
    let publisher = Publisher::new(notify, SortOrder::default(), delay);
    (publisher, updates)
}

#[test]
fn changes_waiting_are_due_after_the_first_and_go_with_the_next_library() {
    let library = Library::open_in_memory().unwrap();
    let (mut publisher, updates) = publisher(Duration::from_secs(60));
    assert_eq!(publisher.due(), None);
    publisher.library_soon();
    let due = publisher.due().expect("waiting");
    publisher.library_soon();
    assert_eq!(
        publisher.due(),
        Some(due),
        "a later change doesn't put it off"
    );
    assert!(updates.try_recv().is_err(), "nothing is sent yet");

    publisher.library(&library);
    assert_eq!(publisher.due(), None);
    assert!(matches!(updates.try_recv(), Ok(Update::Library(_))));
    assert!(matches!(updates.try_recv(), Ok(Update::Missing(_))));
}

#[test]
fn what_was_left_out_of_a_removed_folder_is_dropped_and_sent_only_on_a_change() {
    let (mut publisher, updates) = publisher(Duration::ZERO);
    let link = |path: &str| LeftOut {
        path: path.into(),
        reason: LeftOutReason::Link,
    };
    publisher.left_out = Arc::new(vec![link("/a/1.mp3"), link("/b/1.mp3")]);
    publisher.keep_left_out(&["/a".into(), "/b".into()]);
    assert!(updates.try_recv().is_err());
    publisher.keep_left_out(&["/b".into()]);
    let Ok(Update::LeftOut(files)) = updates.try_recv() else {
        panic!("not sent");
    };
    assert_eq!(*files, [link("/b/1.mp3")]);
}
