pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import NashiApp

// Library: files made with Nashi. Searching or removing never touches files.
Page {
    id: page
    background: null
    padding: 0

    // Ctrl+F / Ctrl+2 in the Home window.
    // The page may only become visible after the tab switch is laid out.
    property bool searchFocusPending: false
    function focusSearch() {
        searchFocusPending = !search.visible
        if (search.visible) {
            search.forceActiveFocus()
            search.selectAll()
        }
    }
    onVisibleChanged: if (visible && searchFocusPending) focusSearch()

    function matches(name, folder) {
        return App.matchesSearch(search.text, name, folder)
    }

    function previewPath(path) {
        App.showPreview(path, App.filteredRecentPaths(search.text))
    }

    function rowShown(row) {
        const index = App.recent.index(row, 0)
        return matches(App.recent.data(index, RecentModel.NameRole), App.recent.data(index, RecentModel.FolderRole))
    }

    // Takes the entry off the list; the file stays. The selection stays on its
    // entry, or moves to the nearest one left when that entry was removed.
    function removeRow(row) {
        const hadFocus = list.activeFocus
        const wasCurrent = row === list.currentIndex
        App.recent.remove(row)
        list.forceLayout() // moves currentIndex along now, not with the next frame
        if (wasCurrent) {
            let next = row
            while (next < App.recent.count && !rowShown(next))
                ++next
            if (next >= App.recent.count) {
                next = row - 1
                while (next >= 0 && !rowShown(next))
                    --next
            }
            list.currentIndex = next
        }
        if (hadFocus && App.recent.count > 0)
            list.forceActiveFocus()
    }

    Dialog {
        id: clearDialog
        objectName: "libraryClearDialog"
        modal: true
        focus: true
        title: qsTr("Clear the Library list?")
        anchors.centerIn: parent
        width: Math.min(420, page.width - 56)
        padding: 22
        topPadding: 8
        onOpened: keepButton.forceActiveFocus()

        background: Rectangle {
            radius: Theme.radiusCard
            color: Theme.surface
            border.width: 1
            border.color: Theme.border
        }
        header: Text {
            text: clearDialog.title
            padding: 22
            bottomPadding: 4
            wrapMode: Text.Wrap
            font.pixelSize: Theme.sizeHeading
            font.weight: Font.Bold
            color: Theme.text
        }
        contentItem: ColumnLayout {
            spacing: 16
            Text {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font.pixelSize: Theme.sizeBody
                color: Theme.secondaryText
                text: qsTr("Only the list is emptied. Your files stay where they are.")
            }
            RowLayout {
                spacing: 8
                Item { Layout.fillWidth: true }
                NButton {
                    id: keepButton
                    kind: "quiet"
                    text: qsTr("Cancel")
                    onClicked: clearDialog.close()
                }
                NButton {
                    objectName: "libraryClearConfirm"
                    kind: "primary"
                    text: qsTr("Clear list")
                    onClicked: {
                        clearDialog.close()
                        App.recent.clear()
                    }
                }
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 28
        anchors.rightMargin: 28
        anchors.bottomMargin: 8
        spacing: 14

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: 8
            PageHeading {
                Layout.fillWidth: true
                title: qsTr("Your Library")
                subtitle: qsTr("Freshly made and ready for another round.")
            }
            NButton {
                objectName: "libraryClearButton"
                Layout.alignment: Qt.AlignBottom
                compact: true
                kind: "quiet"
                iconName: "edit-clear-history"
                text: qsTr("Clear list")
                enabled: App.recent.count > 0
                onClicked: clearDialog.open()
            }
        }

        TextField {
            id: search
            objectName: "librarySearch"
            Layout.fillWidth: true
            visible: App.recent.count > 0
            placeholderText: qsTr("Find a file · Ctrl+F")
            selectByMouse: true
            Keys.onDownPressed: list.forceActiveFocus()
        }

        Text {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: App.recent.count === 0
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            wrapMode: Text.Wrap
            color: Theme.secondaryText
            text: qsTr("Nothing here yet. Files you create with Nashi appear here.")
        }

        ListView {
            id: list
            objectName: "libraryList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: App.recent.count > 0
            clip: true
            model: App.recent
            spacing: 8
            keyNavigationEnabled: true
            ScrollBar.vertical: ScrollBar {}

            delegate: Item {
                id: row
                required property int index
                required property string path
                required property string name
                required property string folder
                required property string when
                required property bool exists
                readonly property bool shown: page.matches(name, folder)
                width: ListView.view.width
                height: shown ? card.implicitHeight : 0
                visible: shown

                Rectangle {
                    id: card
                    anchors.fill: parent
                    implicitHeight: rowLayout.implicitHeight + 24
                    radius: Theme.radiusRow
                    color: Theme.surface
                    border.width: row.ListView.isCurrentItem && list.activeFocus ? 1.5 : 1
                    border.color: row.ListView.isCurrentItem && list.activeFocus ? Theme.gold : Theme.border

                    TapHandler {
                        onTapped: list.currentIndex = row.index
                        onDoubleTapped: if (row.exists) App.actions.open(row.path)
                    }

                    RowLayout {
                        id: rowLayout
                        anchors.fill: parent
                        anchors.leftMargin: 14
                        anchors.rightMargin: 10
                        spacing: 12

                        Rectangle {
                            Layout.preferredWidth: 36
                            Layout.preferredHeight: 36
                            radius: 10
                            color: Theme.inset
                            Image {
                                anchors.centerIn: parent
                                source: "image://icon/" + App.mimeIcon(row.path)
                                sourceSize: Qt.size(48, 48)
                                width: 24
                                height: 24
                                opacity: row.exists ? 1 : 0.4
                            }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2
                            Text {
                                Layout.fillWidth: true
                                elide: Text.ElideMiddle
                                text: row.name
                                font.pixelSize: Theme.sizeBody
                                font.weight: Font.DemiBold
                                font.strikeout: !row.exists
                                color: Theme.text
                            }
                            Text {
                                Layout.fillWidth: true
                                elide: Text.ElideMiddle
                                font.pixelSize: Theme.sizeSmall
                                color: row.exists ? Theme.secondaryText : Theme.danger
                                text: row.exists ? row.when + " · " + row.folder : qsTr("No longer exists")
                            }
                        }
                        NButton {
                            objectName: "recentPreviewButton_" + row.index
                            compact: true
                            kind: "quiet"
                            iconName: "view-preview"
                            Accessible.name: qsTr("Preview")
                            enabled: row.exists
                            onClicked: page.previewPath(row.path)
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Preview · Space")
                        }
                        NButton {
                            objectName: "recentReuseButton_" + row.index
                            compact: true
                            kind: "quiet"
                            iconName: "view-refresh"
                            Accessible.name: qsTr("Use again")
                            enabled: row.exists
                            onClicked: App.reuseFiles([row.path])
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Use again")
                        }
                        NButton {
                            objectName: "recentFloatButton_" + row.index
                            compact: true
                            kind: "quiet"
                            iconName: "pin"
                            Accessible.name: qsTr("Add to Float")
                            enabled: row.exists
                            onClicked: App.addToShelf([row.path])
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Add to Float")
                        }
                        NButton {
                            objectName: "recentShareButton_" + row.index
                            visible: App.shareAvailable
                            compact: true
                            kind: "quiet"
                            iconName: "document-send"
                            Accessible.name: qsTr("Share")
                            enabled: row.exists
                            onClicked: App.showShare([row.path])
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Share")
                        }
                        NButton {
                            compact: true
                            kind: "quiet"
                            iconName: "document-open"
                            Accessible.name: qsTr("Open")
                            enabled: row.exists
                            onClicked: App.actions.open(row.path)
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Open")
                        }
                        NButton {
                            compact: true
                            kind: "quiet"
                            iconName: "folder-open"
                            Accessible.name: qsTr("Show in folder")
                            enabled: row.exists
                            onClicked: App.actions.reveal([row.path])
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Show in folder")
                        }
                        NButton {
                            compact: true
                            kind: "quiet"
                            iconName: "list-remove"
                            Accessible.name: qsTr("Remove from list")
                            onClicked: page.removeRow(row.index)
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Remove from list")
                        }
                    }
                }
            }

            Keys.onDeletePressed: {
                if (currentItem && currentItem.shown)
                    page.removeRow(currentIndex)
            }
            Keys.onSpacePressed: {
                if (currentItem && currentItem.exists)
                    page.previewPath(currentItem.path)
            }
            Keys.onReturnPressed: {
                if (currentItem && currentItem.exists)
                    App.actions.open(currentItem.path)
            }
        }

        Text {
            Layout.fillWidth: true
            visible: App.recent.count > 0
            text: qsTr("↑/↓ choose · Space preview · Enter open · Delete remove from list")
            font.pixelSize: Theme.sizeTiny
            color: Theme.secondaryText
        }
    }
}
