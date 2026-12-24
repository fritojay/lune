use std::cell::RefCell;
use std::rc::Rc;

use gpui::TestAppContext;

use super::*;
use crate::test_util;

/// A view that keeps what it hears.
struct Listener(Vec<Change>);

#[gpui::test]
fn each_call_tells_the_views_what_it_changed_until_they_stop_listening(cx: &mut TestAppContext) {
    let lune = cx.update(test_util::lune);
    let subscription = Rc::new(RefCell::new(None));
    let kept = subscription.clone();
    let heard = cx.new(|cx| {
        *kept.borrow_mut() = Some(lune.on_change(cx, |listener: &mut Listener, change, _| {
            listener.0.push(change);
        }));
        Listener(Vec::new())
    });
    let changes =
        |cx: &mut TestAppContext| heard.update(cx, |listener, _| std::mem::take(&mut listener.0));
    cx.update(|cx| lune.update(cx, |lune| lune.player_mut().set_volume(0.5)));
    assert_eq!(changes(cx), [Change::Playback]);
    cx.update(|cx| lune.update(cx, |lune| lune.player_mut().set_volume(0.5)));
    assert_eq!(changes(cx), [], "nothing changed");
    subscription.take();
    cx.update(|cx| lune.update(cx, |lune| lune.player_mut().set_volume(0.6)));
    assert_eq!(changes(cx), []);
}

impl LuneEntity {
    /// As `Lune` says when only the position moved.
    pub fn emit(&self, change: Change, cx: &mut App) {
        self.0.update(cx, |_, cx| cx.emit(change));
    }
}
