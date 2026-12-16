import QtQuick
import com.lune.player
import lune_app

ScrollingList {
    // The row a dragged track would land before, or -1.
    property int dropRow: -1

    // `rows` keep their order and go before the row now at `to`.
    signal moveRequested(list<int> rows, int to)

    function endDrag(selection: TrackSelection, row: int) {
        if (dropRow >= 0) {
            moveRequested(selection.dragged(row), dropRow)
        }
        dropRow = -1
    }

    // The row a drag at `y` in `item` lands before: the row under it, or the
    // next one from its lower half on.
    function dropTarget(item: Item, y: real): int {
        const p = item.mapToItem(contentItem, 0, y)
        const row = indexAt(0, p.y)
        if (row < 0) {
            return p.y < 0 ? 0 : count
        }
        const under = itemAtIndex(row)
        return p.y - under.y > under.height / 2 ? row + 1 : row
    }

    reuseItems: true
}
