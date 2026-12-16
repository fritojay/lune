pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lune.player
import lune_app

AppDialog {
    id: properties
    title: qsTr("Properties")
    modal: true
    standardButtons: Dialog.Close

    Connections {
        target: TrackProperties
        function onShown() {
            properties.open()
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        Label {
            Layout.fillWidth: true
            text: TrackProperties.message !== "" ? TrackProperties.message : TrackProperties.title
            textFormat: Text.PlainText
            font.bold: true
            elide: Text.ElideMiddle
        }

        Frame {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredHeight: 420
            padding: 0

            ScrollingList {
                id: rows
                anchors.fill: parent
                model: TrackProperties
                visible: !TrackProperties.loading

                section.property: "section"
                section.delegate: Label {
                    required property string section
                    width: ListView.view.width
                    topPadding: 10
                    bottomPadding: 4
                    leftPadding: 8
                    text: section
                    textFormat: Text.PlainText
                    font.bold: true
                }

                delegate: RowLayout {
                    id: row
                    required property string name
                    required property string value
                    required property var date
                    width: ListView.view.width - rows.gutter
                    spacing: 12

                    Label {
                        Layout.preferredWidth: row.width * 0.32
                        Layout.alignment: Qt.AlignTop
                        leftPadding: 16
                        text: row.name
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        opacity: 0.7
                    }
                    TextEdit {
                        Layout.fillWidth: true
                        readOnly: true
                        selectByMouse: true
                        wrapMode: TextEdit.Wrap
                        textFormat: TextEdit.PlainText
                        color: palette.text
                        selectionColor: palette.highlight
                        selectedTextColor: palette.highlightedText
                        text: row.date !== undefined
                              ? new Date(row.date).toLocaleString(Qt.locale(), Locale.ShortFormat)
                              : row.value
                    }
                }
            }

            BusyIndicator {
                anchors.centerIn: parent
                running: TrackProperties.loading
            }
        }

        RowLayout {
            spacing: 8

            Button {
                text: qsTr("Copy as JSON")
                enabled: TrackProperties.found && !TrackProperties.loading
                onClicked: TrackProperties.copyJson()
            }
            Button {
                text: Qt.platform.os === "osx" ? qsTr("Show in Finder") : qsTr("Show in Folder")
                enabled: TrackProperties.revealable
                onClicked: TrackProperties.showInFolder()
            }
        }
    }
}
