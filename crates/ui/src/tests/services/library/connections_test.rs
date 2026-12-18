use std::sync::mpsc;
use std::time::Duration;

use super::*;

fn waiting(gate: &'static Gate) -> mpsc::Receiver<bool> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(gate.wait());
    });
    rx
}

fn leaked() -> &'static Gate {
    Box::leak(Box::default())
}

#[test]
fn connections_wait_for_the_library_thread_and_only_its_first_answer_counts() {
    for opened in [true, false] {
        let gate = leaked();
        let answer = waiting(gate);
        assert!(answer.recv_timeout(Duration::from_millis(50)).is_err());
        let opening = Opening { gate };
        opening.opened(opened);
        opening.opened(!opened);
        drop(opening);
        assert_eq!(answer.recv().unwrap(), opened);
        assert_eq!(gate.wait(), opened);
    }
}

#[test]
fn a_library_thread_that_ends_without_answering_lets_connections_go_on_without_the_library() {
    let gate = leaked();
    let answer = waiting(gate);
    drop(Opening { gate });
    assert!(!answer.recv().unwrap());
}
