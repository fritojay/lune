//! The rows of the track list and the queue, which select, play, open the
//! track menu and reorder alike.

use gpui::{
    App, ClickEvent, Context, Div, DragMoveEvent, MouseButton, MouseDownEvent, Pixels, Point,
    Stateful, Window, div, prelude::*,
};

use lune_ui::services::selection::TrackSource;
use lune_ui::state::track_selection::TrackSelection;

use crate::reorder::{self, DraggedRows};
use crate::theme::Theme;

/// A list's selected rows, and the row a drag of them would land before.
#[derive(Default)]
pub struct TrackRows {
    pub selection: TrackSelection,
    drop_row: Option<usize>,
}

/// A view listing tracks in `TrackRows`.
pub trait RowList: Sized + 'static {
    const SOURCE: TrackSource;
    fn track_rows(&mut self) -> &mut TrackRows;
    fn play(&mut self, row: usize, cx: &mut Context<Self>);
    fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>);
    fn move_rows(&mut self, rows: &[usize], to: usize, cx: &mut Context<Self>);
}

impl TrackRows {
    pub fn is_selected(&self, row: usize) -> bool {
        self.selection.rows().contains(row)
    }

    /// Row `row` of `V`'s list, `last_row` its last: striped, highlighted
    /// while selected, and dragged to a new place when `reorderable`.
    pub fn row<V: RowList>(
        &self,
        row: usize,
        striped: bool,
        reorderable: bool,
        last_row: Option<usize>,
        theme: &Theme,
        cx: &mut Context<V>,
    ) -> Stateful<Div> {
        let selected = self.is_selected(row);
        let hover = theme.hover();
        let drop_row = self
            .drop_row
            .filter(|_| DraggedRows::active(V::SOURCE, cx).is_some());
        div()
            .id(row)
            .relative()
            .w_full()
            .flex()
            .items_center()
            .when(striped, |line| line.bg(theme.stripe()))
            .when(!selected, |line| line.hover(move |s| s.bg(hover)))
            .when(selected, |line| {
                line.bg(theme.highlight).text_color(theme.highlighted_text)
            })
            .on_click(cx.listener(move |list: &mut V, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    list.play(row, cx);
                } else {
                    let keys = event.modifiers();
                    list.track_rows()
                        .selection
                        .edit(|rows| rows.click(row, keys.shift, keys.secondary()));
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |list: &mut V, event: &MouseDownEvent, window, cx| {
                    list.track_rows().selection.edit(|rows| rows.keep(row));
                    list.open_menu(event.position, window, cx);
                }),
            )
            .when(reorderable, |line| {
                let list = cx.entity().downgrade();
                line.on_drag(
                    DraggedRows {
                        source: V::SOURCE,
                        rows: self.selection.rows().dragged(row),
                    },
                    move |rows, at, window, cx| {
                        // A drag let go of off the list left where it last
                        // landed, and the move that starts this one doesn't
                        // reach `on_drag_move`.
                        list.update(cx, |list, _| list.track_rows().drop_row = None)
                            .ok();
                        reorder::preview(rows, at, window, cx)
                    },
                )
                .on_drag_move(cx.listener(
                    move |list: &mut V, event: &DragMoveEvent<DraggedRows>, _, cx| {
                        let rows = list.track_rows();
                        if let Some(to) = reorder::target(V::SOURCE, row, event, cx)
                            && rows.drop_row != Some(to)
                        {
                            rows.drop_row = Some(to);
                            cx.notify();
                        }
                    },
                ))
            })
            .children(reorder::line(row, last_row, drop_row, theme))
    }
}

/// What dropping dragged rows on `V`'s list does: moves them, if they are
/// its own.
pub fn on_drop<V: RowList>(
    cx: &mut Context<V>,
) -> impl Fn(&DraggedRows, &mut Window, &mut App) + 'static {
    cx.listener(|list: &mut V, dragged: &DraggedRows, _, cx| {
        if dragged.source == V::SOURCE
            && let Some(to) = list.track_rows().drop_row.take()
        {
            list.move_rows(&dragged.rows, to, cx);
            cx.notify();
        }
    })
}
