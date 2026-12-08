use super::*;

#[test]
fn capture_rejects_out_of_range_formats() {
    for (rate, channels) in [(0, 2), (1_000_000, 2), (48_000, 0), (48_000, 1000)] {
        let kind = OutputKind::Capture {
            path: None,
            rate,
            channels,
            realtime: false,
        };
        let shared = Arc::new(Shared::new());
        let started = start(kind, Arc::clone(&shared), |_| unreachable!());
        assert!(started.is_err(), "{rate} Hz x{channels} was accepted");
    }
}
