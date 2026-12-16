pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lune.player
import lune_app

// The values of the chosen grouping, or the playlists, which have the same
// roles (`label`, `detail`, `count`, `all`).
ColumnLayout {
    id: filterPane
    readonly property bool listsPlaylists: Filters.sourceKind === "playlists"
    readonly property var rows: listsPlaylists ? Playlists : Filters

    function focusSearch() {
        search.forceActiveFocus()
    }

    spacing: 6

    Connections {
        target: Filters
        function onSearchCleared() {
            search.clear()
            filterList.forceActiveFocus()
        }
    }

    Connections {
        target: Playlists
        function onPlaylistChosen(id: string) {
            Filters.showPlaylist(id)
        }
    }

    // A refresh keeps the list where it was; showing something new starts
    // it at the selection.
    Connections {
        target: Filters
        enabled: !filterPane.listsPlaylists
        function onModelAboutToBeReset() {
            filterList.keepPosition()
        }
        function onRefreshed(reset: bool) {
            if (!reset) {
                filterList.restorePosition()
            }
        }
    }

    // Playlists only reset when they change. A playlist shown afterwards,
    // such as a new one, still comes into view as the current row.
    Connections {
        target: Playlists
        enabled: filterPane.listsPlaylists
        function onModelAboutToBeReset() {
            filterList.keepPosition()
        }
        function onModelReset() {
            filterList.restorePosition()
        }
    }

    PlaylistMenu {
        id: playlistMenu
    }

    Component {
        id: newPlaylist
        NewPlaylistDialog {
            showMade: true
        }
    }

    RowLayout {
        Layout.fillWidth: true
        Layout.margins: 6
        Layout.bottomMargin: 0
        TextField {
            id: search
            Layout.fillWidth: true
            placeholderText: qsTr("Search")
            rightPadding: clearSearch.width
            onTextChanged: Filters.setSearch(text)
            Keys.onEscapePressed: {
                text = ""
                filterList.forceActiveFocus()
            }

            ToolButton {
                id: clearSearch
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                height: parent.height
                width: height
                visible: search.text !== ""
                // Esc already clears from the keyboard, and taking focus would end the typing.
                focusPolicy: Qt.NoFocus
                icon.color: palette.buttonText
                contentItem: ToolIcon {
                    button: clearSearch
                    name: "clear"
                }
                icon.width: 12
                icon.height: 12
                onClicked: search.clear()
            }
        }
    }

    Button {
        Layout.fillWidth: true
        Layout.leftMargin: 6
        Layout.rightMargin: 6
        visible: filterPane.listsPlaylists
        enabled: Playlists.loaded
        text: qsTr("New Playlist…")
        onClicked: newPlaylist.createObject(filterPane).open()
    }

    ScrollingList {
        id: filterList
        Layout.fillWidth: true
        Layout.fillHeight: true
        model: filterPane.rows
        reuseItems: true
        currentIndex: filterPane.rows.currentRow
        // The view follows its (invisible) highlight, which otherwise glides
        // at 400 px/s: at startup it would crawl down to the saved row.
        highlightMoveDuration: 0
        // Only the keys and clicks choose a row: the current index also moves
        // when the model resets or is swapped, which is no choice.
        keyNavigationEnabled: false
        Keys.onUpPressed: {
            decrementCurrentIndex()
            filterPane.rows.select(currentIndex)
        }
        Keys.onDownPressed: {
            incrementCurrentIndex()
            filterPane.rows.select(currentIndex)
        }
        delegate: Rectangle {
            id: filterRow
            required property int index
            required property string label
            required property string detail
            required property int count
            required property bool all
            width: ListView.view.width
            height: detail ? 40 : 28
            color: ListView.isCurrentItem ? palette.highlight
                 : rowArea.containsMouse ? Theme.hoverColor(palette) : "transparent"
            readonly property color textColor: ListView.isCurrentItem ? palette.highlightedText : palette.text

            ColumnLayout {
                anchors.fill: parent
                anchors.leftMargin: 10
                anchors.rightMargin: 10 + filterList.gutter
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Text {
                        Layout.fillWidth: true
                        text: filterRow.label
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: filterRow.textColor
                        font.bold: filterRow.all
                    }
                    Text {
                        text: filterRow.count
                        color: filterRow.textColor
                        opacity: 0.6
                        font.features: { "tnum": 1 }
                    }
                }
                Text {
                    Layout.fillWidth: true
                    visible: filterRow.detail !== ""
                    text: filterRow.detail
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: filterRow.textColor
                    opacity: 0.7
                    font.pointSize: Theme.smallPointSize
                }
            }

            MouseArea {
                id: rowArea
                anchors.fill: parent
                hoverEnabled: true
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                onClicked: mouse => {
                    if (mouse.button === Qt.RightButton) {
                        if (filterPane.listsPlaylists) {
                            playlistMenu.show(filterRow.index)
                        }
                        return
                    }
                    filterPane.rows.select(filterRow.index)
                    filterList.forceActiveFocus()
                }
            }
        }
    }

    CoverArt {
        visible: Player.hasTrack
        readonly property real side: Math.min(parent.width - 12, parent.height / 2)
        Layout.preferredWidth: side
        Layout.preferredHeight: side
        Layout.alignment: Qt.AlignHCenter
        Layout.bottomMargin: 6
        source: Player.cover
        // The thumbnail is already small, and decoding at the width would decode it
        // again at every step of a resize.
        decodeAtSize: false

        MouseArea {
            id: coverArea
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: Filters.showAlbum(Player.currentTrackId)

            PlainToolTip {
                visible: coverArea.containsMouse
                text: qsTr("Go to the album “%1”").arg(Player.album)
            }
        }
    }
}
