//! The rows of the track list and the queue, which select, play, open the
//! track menu and reorder alike.

use gpui::{
    ClickEvent, Context, Div, DragMoveEvent, MouseButton, MouseDownEvent, Pixels, Point, Stateful,
    Window, div, prelude::*,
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
    /// The lists whose rows can be dropped on this one.
    const TAKES: &'static [TrackSource];
    fn track_rows(&mut self) -> &mut TrackRows;
    fn play(&mut self, row: usize, cx: &mut Context<Self>);
    fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>);
    /// Puts `rows` of `source`, one of [`Self::TAKES`], before row `to`.
    fn drop_rows(&mut self, source: TrackSource, rows: &[usize], to: usize, cx: &mut Context<Self>);
}

impl TrackRows {
    pub fn is_selected(&self, row: usize) -> bool {
        self.selection.rows().contains(row)
    }

    /// Row `row` of `V`'s list, `last_row` its last: striped, highlighted
    /// while selected, and dragged to a list that takes it. Rows can be
    /// dropped by it when `takes_drops`.
    pub fn row<V: RowList>(
        &self,
        row: usize,
        striped: bool,
        takes_drops: bool,
        last_row: Option<usize>,
        theme: &Theme,
        cx: &mut Context<V>,
    ) -> Stateful<Div> {
        let selected = self.is_selected(row);
        let hover = theme.hover();
        let drop_row = self
            .drop_row
            .filter(|_| DraggedRows::active(cx).is_some_and(taken_by::<V>));
        let list = cx.entity().downgrade();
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
                // A click that reaches the track pane deselects.
                cx.stop_propagation();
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
            .on_drag(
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
            .when(takes_drops, |line| {
                line.on_drag_move(cx.listener(
                    move |list: &mut V, event: &DragMoveEvent<DraggedRows>, _, cx| {
                        let landing = reorder::landing(row, event.bounds, event.event.position);
                        if landing.is_some() {
                            list.track_rows().drop_row = landing;
                            cx.notify();
                        }
                    },
                ))
            })
            .children(reorder::line(row, last_row, drop_row, theme))
    }
}

fn taken_by<V: RowList>(dragged: &DraggedRows) -> bool {
    V::TAKES.contains(&dragged.source)
}

/// Makes `area`, which holds `V`'s `count` rows, take rows dropped on it:
/// where the line shows, or at the end off the rows.
pub fn drop_area<V: RowList>(area: Div, count: usize, cx: &mut Context<V>) -> Div {
    // Runs before the rows' own listeners, which set where a drag over them
    // lands.
    area.on_drag_move(cx.listener(
        move |list: &mut V, event: &DragMoveEvent<DraggedRows>, _, cx| {
            let over = event.bounds.contains(&event.event.position);
            let drop_row = &mut list.track_rows().drop_row;
            if over || drop_row.is_some() {
                *drop_row = over.then_some(count);
                cx.notify();
            }
        },
    ))
    .on_drop(cx.listener(|list: &mut V, dragged: &DraggedRows, _, cx| {
        if taken_by::<V>(dragged)
            && let Some(to) = list.track_rows().drop_row.take()
        {
            let rows: Vec<usize> = dragged.rows.iter().copied().collect();
            list.drop_rows(dragged.source, &rows, to, cx);
            cx.notify();
        }
    }))
}
