pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lune.player
import lune_app

AppDialog {
    title: qsTr("Log")
    modal: true
    standardButtons: Dialog.Close

    onAboutToShow: {
        log.text = Preferences.readLog()
        log.cursorPosition = log.length
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        ColumnLayout {
            Layout.fillWidth: true
            visible: Preferences.logFile !== ""
            spacing: 4

            Label {
                text: qsTr("Log file")
                font.bold: true
            }
            TextField {
                Layout.fillWidth: true
                readOnly: true
                selectByMouse: true
                text: Preferences.logFile
                Component.onCompleted: cursorPosition = 0
            }
        }

        Frame {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredHeight: 360
            padding: 0

            ScrollView {
                anchors.fill: parent

                TextArea {
                    id: log
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    // QML can't ask for a style hint, so each platform's own monospace font.
                    font.family: Qt.platform.os === "windows" ? "Consolas"
                               : Qt.platform.os === "osx" ? "Menlo" : "monospace"
                    font.pointSize: Theme.smallPointSize
                    background: null
                }
            }
        }

        RowLayout {
            spacing: 8

            Button {
                text: qsTr("Copy Log")
                onClicked: {
                    Preferences.copyLog()
                    copied.show(qsTr("Log copied"))
                }
            }
            Button {
                text: qsTr("Copy Log Path")
                visible: Preferences.logFile !== ""
                onClicked: {
                    Preferences.copyLogFile()
                    copied.show(qsTr("Log path copied"))
                }
            }
        }
    }

    Toast {
        id: copied
    }
}
