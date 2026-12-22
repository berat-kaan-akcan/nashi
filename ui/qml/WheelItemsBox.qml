pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import NashiApp

// Settings: which items the drag wheel offers. The Home page always offers all.
SectionBox {
    id: box
    title: qsTr("Items on the wheel")

    readonly property Settings settings: App.settings
    property string mode: "convert"
    readonly property var modes: [
        { mode: "convert", title: qsTr("Convert") },
        { mode: "tools", title: qsTr("Tools") },
        { mode: "actions", title: qsTr("Actions") }
    ]
    property var groups: []
    property var hidden: []
    readonly property var ids: groups.reduce((all, group) => all.concat(group.items.map(i => i.id)), [])
    readonly property int visibleCount: ids.filter(id => !hidden.includes(id)).length

    function refresh() {
        groups = App.wheelChoices.groups(mode)
        hidden = settings.hiddenWheelItems(mode)
    }
    onModeChanged: refresh()
    Component.onCompleted: {
        refresh()
        App.wheelChoices.load()
    }

    Connections {
        target: App.wheelChoices
        function onChanged() { box.refresh() }
    }
    Connections {
        target: box.settings
        function onHiddenWheelItemsChanged() { box.hidden = box.settings.hiddenWheelItems(box.mode) }
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 6
        Repeater {
            model: box.modes
            delegate: NButton {
                required property var modelData
                objectName: "wheelItemsTab_" + modelData.mode
                compact: true
                kind: box.mode === modelData.mode ? "primary" : "secondary"
                text: modelData.title
                onClicked: box.mode = modelData.mode
            }
        }
        Item { Layout.fillWidth: true }
        Text {
            objectName: "wheelItemsCount"
            visible: box.ids.length > 0
            text: qsTr("%1 of %2 shown").arg(box.visibleCount).arg(box.ids.length)
            font.pixelSize: Theme.sizeSmall
            color: Theme.secondaryText
        }
        NButton {
            objectName: "wheelItemsShowAll"
            compact: true
            kind: "quiet"
            text: qsTr("Show all")
            enabled: box.hidden.length > 0
            onClicked: box.settings.showAllWheelItems(box.mode)
        }
    }

    Repeater {
        model: box.groups
        delegate: ColumnLayout {
            id: group
            required property var modelData
            Layout.fillWidth: true
            spacing: 6
            Text {
                visible: text.length > 0
                text: group.modelData.title
                font.pixelSize: Theme.sizeSmall
                font.weight: Font.DemiBold
                color: Theme.secondaryText
            }
            Flow {
                Layout.fillWidth: true
                spacing: 6
                Repeater {
                    model: group.modelData.items
                    delegate: NButton {
                        id: chip
                        required property var modelData
                        readonly property bool shown: !box.hidden.includes(modelData.id)
                        objectName: "wheelItem_" + modelData.id
                        compact: true
                        selected: shown
                        text: modelData.title
                        // The actions wheel keeps at least one action.
                        enabled: !(box.mode === "actions" && shown && box.visibleCount === 1)
                        Accessible.role: Accessible.CheckBox
                        Accessible.checkable: true
                        Accessible.checked: shown
                        onClicked: box.settings.setWheelItemHidden(box.mode, modelData.id, shown)
                    }
                }
            }
        }
    }

    Text {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: qsTr("Click an item to hide it or show it again. This only changes the drag wheel; the Home page still offers everything.")
        font.pixelSize: Theme.sizeSmall
        color: Theme.secondaryText
    }
}
