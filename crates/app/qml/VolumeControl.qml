import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lune.player
import lune_app

RowLayout {
    spacing: 4

    KeyToolButton {
        id: speaker
        contentItem: ToolIcon {
            button: speaker
            name: Player.muted ? "volume-muted" : Player.volume < 0.5 ? "volume-low" : "volume-high"
        }
        icon.color: palette.buttonText
        onClicked: volumePopup.opened ? Player.toggleMute() : volumePopup.open()

        Popup {
            id: volumePopup
            x: (speaker.width - width) / 2
            y: -height - 4
            padding: 0
            focus: true
            closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent

            contentItem: Item {
                implicitWidth: volumeSlider.implicitWidth + 16
                implicitHeight: 136

                Slider {
                    id: volumeSlider
                    anchors.fill: parent
                    anchors.margins: 8
                    focus: true
                    orientation: Qt.Vertical
                    from: 0
                    to: 1
                    value: Player.volume
                    onMoved: Player.setVolume(value)
                }
            }
        }
    }
    Label {
        id: volumeLabel
        // Wide enough for "100%", so the speaker doesn't shift.
        Layout.preferredWidth: fullVolume.width
        text: qsTr("%1%").arg(Math.round(Player.volume * 100))
        opacity: 0.7
        TextMetrics {
            id: fullVolume
            font: volumeLabel.font
            text: qsTr("%1%").arg(100)
        }
    }
}
