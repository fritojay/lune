pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lune.player
import lune_app

AppDialog {
    id: unavailable
    title: qsTr("Unavailable Tracks")
    modal: true
    standardButtons: Dialog.Close

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            opacity: 0.7
            text: qsTr("These files were in your library but can no longer be found, for example because a drive is disconnected or the files were moved or deleted. They are hidden from the library and come back if the files reappear. Removing one forgets it and its play history, and takes it out of the queue and your playlists; your files are not touched.")
        }

        Frame {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredHeight: 360
            padding: 0

            ScrollingList {
                id: trackList
                anchors.fill: parent
                model: MissingModel {
                    // Qt Bridge objects have no constructor hook, so the model starts
                    // following the library's changes here. Without this call it stays
                    // empty and never updates.
                    Component.onCompleted: watch()
                }

                Label {
                    anchors.centerIn: parent
                    visible: Library.missingCount === 0
                    opacity: 0.6
                    text: qsTr("No unavailable tracks")
                }

                delegate: ItemDelegate {
                    id: row
                    required property string label
                    required property string path
                    required property real missingSince
                    required property real trackId
                    width: ListView.view.width
                    contentItem: RowLayout {
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2
                            RowLayout {
                                Label {
                                    Layout.fillWidth: true
                                    text: row.label
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                }
                                Label {
                                    text: qsTr("Since %1").arg(new Date(row.missingSince).toLocaleDateString(Qt.locale(), Locale.ShortFormat))
                                    opacity: 0.7
                                }
                            }
                            Label {
                                Layout.fillWidth: true
                                text: row.path
                                textFormat: Text.PlainText
                                elide: Text.ElideMiddle
                                opacity: 0.7
                            }
                        }
                        Button {
                            text: qsTr("Remove")
                            flat: true
                            onClicked: {
                                if (Library.missingIsListed(row.trackId)) {
                                    confirmRemoveOne.createObject(unavailable, {
                                        trackId: row.trackId,
                                        label: row.label,
                                        listed: Library.listedMissing(row.trackId)
                                    }).open()
                                } else {
                                    Library.forgetMissing(row.trackId)
                                }
                            }
                        }
                    }
                }
            }
        }

        Button {
            text: qsTr("Remove All…")
            enabled: Library.missingCount > 0
            onClicked: confirmRemoveAll.createObject(unavailable, {
                listed: Library.listedAllMissing()
            }).open()
        }
    }

    // Only asked for a track the queue or a playlist holds.
    Component {
        id: confirmRemoveOne
        ConfirmDialog {
            required property real trackId
            required property string label
            required property string listed
            title: qsTr("Remove Unavailable Track?")
            acceptText: qsTr("Remove")
            text: [qsTr("“%1” and its play history will be forgotten.").arg(label), listed].join(" ")
            onAccepted: Library.forgetMissing(trackId)
        }
    }

    Component {
        id: confirmRemoveAll
        ConfirmDialog {
            required property string listed
            title: qsTr("Remove All Unavailable Tracks?")
            acceptText: qsTr("Remove All")
            text: [qsTr("%n track(s) and their play history will be forgotten.", "", Library.missingCount),
                   listed,
                   qsTr("Files that come back later are added as new tracks.")].filter(part => part !== "").join(" ")
            onAccepted: Library.forgetAllMissing()
        }
    }
}
