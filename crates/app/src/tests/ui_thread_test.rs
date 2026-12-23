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
fn a_call_that_changes_nothing_shown_redraws_nothing(cx: &mut TestAppContext) {
    let counter = cx.new(|cx| Counter {
        count: 0,
        ui: Some(GpuiThread::redrawing_changes(cx, |c: &Counter| c.count / 2)),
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
    let mut redraws = Vec::new();
    for count in [0, 0, 1, 2, 2, 5] {
        ui.invoke(move |counter| counter.count = count);
        cx.run_until_parked();
        redraws.push(notified.replace(0));
    }
    assert_eq!(redraws, [0, 0, 0, 1, 0, 1]);

    // A click changes and redraws the entity itself.
    counter.update(cx, |counter, cx| {
        counter.count = 8;
        cx.notify();
    });
    cx.run_until_parked();
    notified.set(0);
    ui.invoke(|counter| counter.count = 5);
    cx.run_until_parked();
    assert_eq!(notified.get(), 1, "a call that undoes a click");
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
            Change::OutputDevice,
            cx,
            |listener: &mut Listener, _| {
                listener.heard += 1;
            },
        )),
    });
    session::output_device_changed();
    // Queued, so not heard inside the change.
    assert_eq!(listener.read_with(cx, |listener, _| listener.heard), 0);
    cx.run_until_parked();
    assert_eq!(listener.read_with(cx, |listener, _| listener.heard), 1);
    listener.update(cx, |listener, _| listener.subscription = None);
    session::output_device_changed();
    cx.run_until_parked();
    assert_eq!(listener.read_with(cx, |listener, _| listener.heard), 1);
}
