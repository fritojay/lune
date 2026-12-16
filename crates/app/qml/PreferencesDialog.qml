pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.lune.player
import lune_app

AppDialog {
    id: preferences

    title: qsTr("Preferences")
    modal: true
    onAboutToShow: Preferences.refreshOutputDevices()
    standardButtons: Dialog.Close
    // Its content scrolls, so the dialog can be smaller than it.
    minimumHeight: 240

    signal showLeftOutRequested()

    Connections {
        target: Preferences
        function onSortOrderChanged() {
            Library.resort()
        }
    }

    // A tint of the text color: palette.mid barely shows on macOS.
    component SectionDivider: Divider {
        Layout.fillWidth: true
        color: Theme.tint(palette, 0.45)
        Layout.topMargin: 8
        Layout.bottomMargin: 8
    }

    AddFolderDialog {
        id: folderDialog
    }

    // Removing a folder deletes its tracks from the library. Adding it back
    // gives them new ids, so playlists and play history never get them back.
    Component {
        id: confirmRemove
        ConfirmDialog {
            required property string path
            // Library.listedInFolder: what in the queue and playlists goes too.
            required property string listed
            title: qsTr("Remove Folder")
            acceptText: qsTr("Remove")
            text: [qsTr("Remove “%1” from the library? Its tracks are also taken out of the queue, your playlists, and Recently Played, even if you add the folder again.").arg(path),
                   listed,
                   qsTr("The files themselves are not touched.")].filter(part => part !== "").join(" ")
            onAccepted: Library.removeFolder(path)
        }
    }

    Flickable {
        anchors.fill: parent
        implicitHeight: content.implicitHeight
        contentHeight: content.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ListScrollBar {
            id: scrollBar
        }

        ColumnLayout {
            id: content
            width: parent.width - scrollBar.gutter
            spacing: 8

            Label {
                text: qsTr("Library Folders")
                font.bold: true
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                opacity: 0.7
                text: qsTr("Music in these folders is in your library. Changes on disk are picked up automatically. Files are never modified.")
            }

            Frame {
                Layout.fillWidth: true
                Layout.preferredHeight: folderList.count === 0 ? 2 * Theme.rowHeight : Math.min(folderList.contentHeight, 200)
                padding: 0

                ScrollingList {
                    id: folderList
                    anchors.fill: parent
                    model: Library.folders

                    Label {
                        anchors.centerIn: parent
                        visible: folderList.count === 0
                        opacity: 0.6
                        text: qsTr("No folders yet")
                    }

                    delegate: ItemDelegate {
                        id: folderRow
                        required property var modelData
                        width: ListView.view.width
                        contentItem: RowLayout {
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2
                                Label {
                                    Layout.fillWidth: true
                                    text: folderRow.modelData.path
                                    textFormat: Text.PlainText
                                    elide: Text.ElideMiddle
                                }
                                Label {
                                    Layout.fillWidth: true
                                    visible: folderRow.modelData.scanTimes !== undefined
                                    text: folderRow.modelData.scanTimes ?? ""
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                    font.pointSize: Theme.smallPointSize
                                    opacity: 0.7
                                }
                            }
                            Label {
                                readonly property var scanned: folderRow.modelData.lastScanned
                                text: scanned === undefined ? qsTr("Not scanned yet")
                                                            : qsTr("Scanned %1").arg(new Date(scanned).toLocaleString(Qt.locale(), Locale.ShortFormat))
                                opacity: 0.7
                            }
                            Button {
                                text: qsTr("Remove")
                                flat: true
                                onClicked: confirmRemove.createObject(preferences.parent, {
                                    path: folderRow.modelData.path,
                                    listed: Library.listedInFolder(folderRow.modelData.path)
                                }).open()
                            }
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                visible: Library.leftOut !== ""
                Label {
                    Layout.fillWidth: true
                    text: Library.leftOut
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    opacity: 0.7
                }
                Button {
                    text: qsTr("Show Files…")
                    flat: true
                    onClicked: preferences.showLeftOutRequested()
                }
            }

            RowLayout {
                Layout.fillWidth: true
                Button {
                    text: qsTr("Add Folder…")
                    onClicked: folderDialog.open()
                }
                Button {
                    text: qsTr("Rescan Now")
                    enabled: Library.folders.length > 0
                    onClicked: Library.rescan()
                }
                Label {
                    Layout.fillWidth: true
                    visible: Library.busy
                    text: Library.status
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    opacity: 0.7
                }
            }

            SectionDivider {}

            Label {
                text: qsTr("Scan at Launch")
                font.bold: true
            }

            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                opacity: 0.7
                text: qsTr("How the library folders are checked for changes made while Lune was closed. Takes effect the next time Lune starts.")
            }

            // The tips below are a sentence or two: capped widths make them wrap
            // instead of running across the screen.
            RowLayout {
                PlainRadioButton {
                    id: quickScan
                    text: qsTr("Quick scan")
                    checked: !Preferences.thoroughStartupScan
                    onToggled: Preferences.thoroughStartupScan = false
                    PlainToolTip {
                        visible: quickScan.hovered
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Looks only in folders whose files were added, removed, or renamed. Fast, but misses tags edited in files that were already there.")
                    }
                }
                PlainRadioButton {
                    id: thoroughScan
                    text: qsTr("Thorough scan")
                    checked: Preferences.thoroughStartupScan
                    onToggled: Preferences.thoroughStartupScan = true
                    PlainToolTip {
                        visible: thoroughScan.hovered
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Checks every file, so tags edited in place are picked up too. Slower on large libraries, network shares, and spinning disks.")
                    }
                }
            }

            CheckBox {
                id: dailyThorough
                text: qsTr("Scan thoroughly if there hasn't been a thorough scan in 24 hours")
                enabled: !Preferences.thoroughStartupScan
                checked: Preferences.dailyThoroughScan
                onToggled: Preferences.dailyThoroughScan = checked
                PlainToolTip {
                    visible: dailyThorough.hovered
                    width: Math.min(implicitWidth, 360)
                    text: qsTr("Makes a quick scan at launch thorough for each folder that hasn't had a thorough scan in the last 24 hours. Rescan Now always scans thoroughly.")
                }
            }

            SectionDivider {}

            Label {
                text: qsTr("Audio Output")
                font.bold: true
            }

            ComboBox {
                Layout.fillWidth: true
                model: Preferences.outputDevices
                currentIndex: Preferences.outputDevice
                onActivated: index => Preferences.outputDevice = index
            }

            CheckBox {
                text: qsTr("Gapless playback")
                checked: Preferences.gapless
                onToggled: Preferences.gapless = checked
            }

            SectionDivider {}

            RowLayout {
                Layout.fillWidth: true
                Label {
                    text: qsTr("ReplayGain")
                    HoverHandler {
                        id: replayGainHover
                    }
                    PlainToolTip {
                        visible: replayGainHover.hovered
                        x: 0
                        y: -height - 4
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Some tracks are much louder than others, so you keep turning the volume up and down. ReplayGain does that for you. It only works on tracks that have loudness info saved in them, which a tagging program can add. Lune reads that info, but can't add it.")
                    }
                }
                ComboBox {
                    id: replayGainMode
                    Layout.fillWidth: true
                    model: Preferences.replayGainModes
                    currentIndex: Preferences.replayGainMode
                    onActivated: index => Preferences.replayGainMode = index
                    PlainToolTip {
                        visible: replayGainMode.hovered
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Track gain: every track plays about as loud as every other track. Good for shuffle.\n\nAlbum gain: every album plays about as loud as every other album. Inside an album, a soft track stays soft and a loud one stays loud, the way the artist made it. Good for whole albums.\n\nAlbum gain, track gain on shuffle: album gain when the queue plays in order, track gain when it's shuffled.\n\nIf a track only has one of the two, that one is used. Tracks are never made so loud that they crackle.")
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                enabled: Preferences.replayGainOn
                Label {
                    text: qsTr("Gain for tracks with loudness info")
                }
                Slider {
                    id: preampSlider
                    Layout.fillWidth: true
                    from: Preferences.minPreamp
                    to: Preferences.maxPreamp
                    stepSize: 0.5
                    snapMode: Slider.SnapAlways
                    value: Preferences.replayGainPreamp
                    // Each change decodes the playing track again, so it is saved
                    // once per drag, and once keyboard steps pause.
                    onMoved: if (!pressed) {
                        preampSave.restart()
                    }
                    onPressedChanged: if (!pressed) {
                        preampSave.stop()
                        Preferences.replayGainPreamp = value
                    }
                    Timer {
                        id: preampSave
                        interval: 400
                        onTriggered: Preferences.replayGainPreamp = preampSlider.value
                    }
                    PlainToolTip {
                        visible: preampSlider.hovered
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Evening tracks out usually makes them a bit quieter. Slide right to make them louder, or left to make them quieter. Tracks never get so loud that they crackle, so some may not get any louder.")
                    }
                }
                Label {
                    text: qsTr("%1 dB").arg((preampSlider.value > 0 ? "+" : "") + preampSlider.value.toFixed(1))
                }
            }

            RowLayout {
                Layout.fillWidth: true
                enabled: Preferences.replayGainOn
                Label {
                    text: qsTr("Gain for tracks without loudness info")
                }
                Slider {
                    id: untaggedSlider
                    Layout.fillWidth: true
                    from: Preferences.minUntagged
                    to: Preferences.maxUntagged
                    stepSize: 0.5
                    snapMode: Slider.SnapAlways
                    value: Preferences.replayGainUntagged
                    // Each change decodes the playing track again, so it is saved
                    // once per drag, and once keyboard steps pause.
                    onMoved: if (!pressed) {
                        untaggedSave.restart()
                    }
                    onPressedChanged: if (!pressed) {
                        untaggedSave.stop()
                        Preferences.replayGainUntagged = value
                    }
                    Timer {
                        id: untaggedSave
                        interval: 400
                        onTriggered: Preferences.replayGainUntagged = untaggedSlider.value
                    }
                    PlainToolTip {
                        visible: untaggedSlider.hovered
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Tracks without loudness info can't be evened out, so they may sound too loud next to the others. Slide left to make them quieter. They can't be made louder: without the info, Lune can't tell how loud they can go before they crackle.")
                    }
                }
                Label {
                    text: qsTr("%1 dB").arg((untaggedSlider.value > 0 ? "+" : "") + untaggedSlider.value.toFixed(1))
                }
            }

            SectionDivider {}

            Label {
                text: qsTr("Appearance")
                font.bold: true
            }

            RowLayout {
                component SchemeButton: PlainRadioButton {
                    required property string scheme
                    checked: Preferences.colorScheme === scheme
                    onToggled: Preferences.colorScheme = scheme
                }
                SchemeButton {
                    scheme: "system"
                    text: qsTr("System")
                }
                SchemeButton {
                    scheme: "light"
                    text: qsTr("Light")
                }
                SchemeButton {
                    scheme: "dark"
                    text: qsTr("Dark")
                }
            }

            SectionDivider {}

            Label {
                text: qsTr("Sort Order")
                font.bold: true
            }

            RowLayout {
                PlainRadioButton {
                    id: lexicographicalSort
                    text: qsTr("Lexicographical")
                    checked: Preferences.sortOrder === "lexicographical"
                    onToggled: Preferences.sortOrder = "lexicographical"
                    PlainToolTip {
                        visible: lexicographicalSort.hovered
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Sorts using leading articles (A, An, The)")
                    }
                }
                PlainRadioButton {
                    id: naturalSort
                    text: qsTr("Natural")
                    checked: Preferences.sortOrder === "natural"
                    onToggled: Preferences.sortOrder = "natural"
                    PlainToolTip {
                        visible: naturalSort.hovered
                        width: Math.min(implicitWidth, 360)
                        text: qsTr("Ignore leading articles (A, An, The)")
                    }
                }
            }

            SectionDivider {}

            Label {
                text: qsTr("Scrolling")
                font.bold: true
            }

            RowLayout {
                Layout.fillWidth: true
                Label {
                    text: qsTr("Mouse wheel speed")
                }
                Slider {
                    id: scrollSpeedSlider
                    Layout.fillWidth: true
                    from: Preferences.minScrollSpeed
                    to: Preferences.maxScrollSpeed
                    stepSize: 1
                    snapMode: Slider.SnapAlways
                    value: Preferences.scrollSpeed
                    // Once per drag, not per step; keyboard steps aren't pressed.
                    onMoved: if (!pressed) {
                        Preferences.scrollSpeed = value
                    }
                    onPressedChanged: if (!pressed) {
                        Preferences.scrollSpeed = value
                    }
                }
                Label {
                    text: qsTr("%1×").arg(scrollSpeedSlider.value)
                }
            }
        }
    }
}
