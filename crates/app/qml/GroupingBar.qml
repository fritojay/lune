pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import com.lune.player
import lune_app

RowLayout {
    spacing: 2
    SourcesModel {
        id: sources
        // Qt Bridge objects have no constructor hook, so the model starts
        // following the library's changes here. Without this call it stays
        // empty and never updates.
        Component.onCompleted: watch()
    }

    component VerticalSectionDivider: Divider {
        Layout.fillWidth: false
        Layout.fillHeight: true
        color: Theme.tint(palette, 0.45)
        Layout.topMargin: 8
        Layout.bottomMargin: 8
    }
    Repeater {
        model: sources
        RowLayout {
            id: entry
            spacing: 0
            required property string kind
            required property string sourceId
            required property bool current
            required property string title
            VerticalSectionDivider {
                visible: entry.kind === "playlists"
            }
            ToggleToolButton {
                id: tab
                implicitHeight: 34
                leftPadding: 12
                rightPadding: 12
                text: entry.title
                font.bold: entry.current
                toggledOn: entry.current
                onToggleRequested: {
                    sources.choose(entry.sourceId)
                    Filters.showSource(entry.sourceId)
                }
                contentItem: Item {
                    implicitWidth: widest.implicitWidth
                    implicitHeight: label.implicitHeight
                    // Sized for bold text, so choosing a tab doesn't shift the others.
                    Text {
                        id: widest
                        visible: false
                        text: tab.text
                        font.family: tab.font.family
                        font.pointSize: tab.font.pointSize
                        font.bold: true
                    }
                    Text {
                        id: label
                        anchors.centerIn: parent
                        text: tab.text
                        font: tab.font
                        color: tab.palette.buttonText
                        opacity: entry.current || tab.hovered ? 1 : 0.7
                    }
                }
                background: Rectangle {
                    color: tab.down || tab.hovered ? Theme.tint(tab.palette, 0.07)
                                                : "transparent"
                    radius: 4
                    border.width: tab.visualFocus ? 1 : 0
                    border.color: tab.palette.highlight
                    Rectangle {
                        anchors.bottom: parent.bottom
                        anchors.horizontalCenter: parent.horizontalCenter
                        width: parent.width - 16
                        height: 2
                        radius: 1
                        visible: entry.current
                        color: tab.palette.highlight
                    }
                }
            }
        }
    }
}
