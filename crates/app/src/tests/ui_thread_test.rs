use gpui::{AppContext, TestAppContext};

use super::*;

struct Counter {
    count: u32,
    ui: Option<GpuiThread<Counter>>,
}

#[gpui::test]
fn a_call_from_another_thread_runs_on_the_entity_and_redraws_it(cx: &mut TestAppContext) {
    let counter = cx.new(|cx| Counter {
        count: 0,
        ui: Some(GpuiThread::new(cx)),
    });
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = notified.clone();
    cx.update(|cx| {
        cx.observe(&counter, move |_, _| seen.set(seen.get() + 1))
            .detach()
    });
    let ui = counter
        .read_with(cx, |counter, _| counter.ui.clone())
        .unwrap();
    std::thread::spawn(move || ui.invoke(|counter| counter.count += 1))
        .join()
        .unwrap();
    cx.run_until_parked();
    assert_eq!(counter.read_with(cx, |counter, _| counter.count), 1);
    assert_eq!(notified.get(), 1);
}

#[gpui::test]
fn calls_stop_once_the_entity_is_gone(cx: &mut TestAppContext) {
    let counter = cx.new(|cx| Counter {
        count: 0,
        ui: Some(GpuiThread::new(cx)),
    });
    let ui = counter.update(cx, |counter, _| counter.ui.take()).unwrap();
    drop(counter);
    cx.run_until_parked();
    ui.invoke(|counter| counter.count += 1);
    cx.run_until_parked();
}

struct Listener {
    heard: u32,
    subscription: Option<Subscription>,
}

#[gpui::test]
fn a_change_reaches_the_entity_until_its_subscription_drops(cx: &mut TestAppContext) {
    let listener = cx.new(|cx| Listener {
        heard: 0,
        subscription: Some(on_change(
            Change::Queue,
            cx,
            |listener: &mut Listener, _| {
                listener.heard += 1;
            },
        )),
    });
    session::queue_edited();
    // Queued, so not heard inside the change.
    assert_eq!(listener.read_with(cx, |listener, _| listener.heard), 0);
    cx.run_until_parked();
    assert_eq!(listener.read_with(cx, |listener, _| listener.heard), 1);
    listener.update(cx, |listener, _| listener.subscription = None);
    session::queue_edited();
    cx.run_until_parked();
    assert_eq!(listener.read_with(cx, |listener, _| listener.heard), 1);
}
