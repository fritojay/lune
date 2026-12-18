//! `--bench` as QML drives it: the [`Bench`] measurements.

use qtbridge::{QmlObject, qobject};

use crate::qt::QtThread;
use lune_ui::services::session::{self, Change};
use lune_ui::state::bench::Bench;

#[derive(Default)]
pub struct BenchProbe {
    bench: Bench,
}

#[qobject(ConvertToCamelCase)]
impl BenchProbe {
    qproperty!("enabled", Read = enabled, Constant);

    /// The library's first view is shown; time to start scrolling.
    #[qsignal]
    fn list_filled(&mut self);

    fn enabled(&self) -> bool {
        self.bench.enabled()
    }

    /// Follows the view from now on, when enabled.
    #[qslot]
    fn watch(&mut self) {
        if !self.bench.enabled() {
            return;
        }
        for change in [Change::View, Change::ViewRefreshed] {
            session::on_change(QtThread(self.get_thread_handle()), change, |probe| {
                if probe.bench.view_shown() {
                    probe.list_filled();
                }
            })
            .detach();
        }
    }

    #[qslot]
    fn first_frame(&mut self) {
        self.bench.first_frame();
    }

    #[qslot]
    fn begin_phase(&mut self, name: String) {
        self.bench.begin_phase(name);
    }

    /// One animation tick; `seconds` is the time since the previous one.
    #[qslot]
    fn frame(&mut self, seconds: f64) {
        self.bench.frame(seconds);
    }

    #[qslot]
    fn finish(&mut self, refresh_hz: f64) {
        self.bench.finish(refresh_hz);
    }
}
