use rtrb::RingBuffer;

use super::*;

#[test]
fn discards_that_do_not_fit_are_kept_in_order_and_pushed_later() {
    let (ring, _samples) = RingBuffer::new(64);
    let (discards_tx, mut discards) = RingBuffer::new(1);
    let (wake, _wakes) = Waker::detached();
    let mut writer = RingWriter::new(2, Arc::new(Shared::new()), ring, discards_tx, wake);
    for _ in 0..3 {
        writer.pending().extend([0.0; 8]);
        writer.push();
        writer.discard_all();
    }
    for written in [4, 8, 12] {
        let range = discards.pop().expect("a discard was lost");
        assert_eq!((range.from, range.to), (0, written));
        assert!(discards.pop().is_err(), "only one fits");
        writer.push();
    }
    assert!(discards.pop().is_err());
}
