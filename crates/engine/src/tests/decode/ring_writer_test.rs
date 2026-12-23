use rtrb::RingBuffer;

use super::*;
use crate::output::Renderer;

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

#[test]
fn the_silence_after_a_discard_is_expected_as_soon_as_the_output_applies_it() {
    let discards: [fn(&mut RingWriter); 2] = [RingWriter::discard_all, |w| w.discard_from(4)];
    for (kept, discard) in [0, 4].into_iter().zip(discards) {
        let shared = Arc::new(Shared::new());
        let (ring, samples) = RingBuffer::new(64);
        let (discards_tx, discards_rx) = RingBuffer::new(4);
        let (wake, _wakes) = Waker::detached();
        let mut writer = RingWriter::new(2, Arc::clone(&shared), ring, discards_tx, wake);
        let mut renderer = Renderer::new(samples, discards_rx, 2, Arc::clone(&shared));
        writer.pending().extend([0.5; 16]);
        writer.push();
        shared.expecting_data.store(true, Ordering::Release);
        discard(&mut writer);
        assert_eq!(renderer.render(&mut [0.0; 32]), kept);
        assert_eq!(shared.underruns.load(Ordering::Relaxed), 0);
    }
}
