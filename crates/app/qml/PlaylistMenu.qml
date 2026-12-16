pragma ComponentBehavior: Bound
import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import com.lune.player
import lune_app

Menu {
    id: playlistMenu
    property string playlistId
    property string name

    function show(row: int) {
        playlistId = Playlists.idAt(row)
        name = Playlists.nameAt(row)
        if (playlistId !== "") {
            popup()
        }
    }

    MenuItem {
        text: qsTr("Rename…")
        onTriggered: {
            const id = playlistMenu.playlistId
            const dialog = nameDialog.createObject(playlistMenu.parent,
                                                   { title: qsTr("Rename Playlist"), name: playlistMenu.name })
            dialog.chosen.connect(name => Playlists.rename(id, name))
            dialog.open()
        }
    }
    MenuItem {
        text: qsTr("Export…")
        onTriggered: {
            const file = playlistMenu.name.replace(/[\/\\]/g, "-") + ".m3u8"
            exportDialog.createObject(playlistMenu.parent, {
                playlistId: playlistMenu.playlistId,
                selectedFile: StandardPaths.writableLocation(StandardPaths.MusicLocation) + "/" + encodeURIComponent(file)
            }).open()
        }
    }
    MenuItem {
        text: qsTr("Delete…")
        onTriggered: confirmDelete.createObject(playlistMenu.parent,
                                                { playlistId: playlistMenu.playlistId, name: playlistMenu.name }).open()
    }

    Component {
        id: nameDialog
        PlaylistNameDialog {}
    }

    Component {
        id: exportDialog
        FileDialog {
            id: dialog
            required property string playlistId
            title: qsTr("Export Playlist")
            fileMode: FileDialog.SaveFile
            nameFilters: [qsTr("M3U8 playlists (*.m3u8)"), qsTr("M3U playlists (*.m3u)")]
            defaultSuffix: "m3u8"
            onAccepted: {
                const message = Playlists.exportPlaylist(playlistId, selectedFile.toString())
                if (message !== "") {
                    notice.createObject(playlistMenu.parent, { title: qsTr("Export Playlist"), text: message }).open()
                }
                dialog.destroy()
            }
            onRejected: dialog.destroy()
        }
    }

    Component {
        id: notice
        NoticeDialog {}
    }

    Component {
        id: confirmDelete
        ConfirmDialog {
            required property string playlistId
            required property string name
            title: qsTr("Delete Playlist")
            acceptText: qsTr("Delete")
            text: qsTr("Delete “%1”? Its tracks stay in your library.").arg(name)
            onAccepted: Playlists.remove(playlistId)
        }
    }
}
