// A dropdown list of texts. UICore.ComboBox takes only entries declared in QML, so the panel's lists, which come from the
// effect, use this. `picked(value, index)` is sent when the user chooses an entry other than the current one.
import QtQuick
import QtQuick.Controls
import com.leftangle.UICore 1.0 as UICore

Rectangle {
    id: dd

    property var entries: []
    property string current: ""
    property string placeholder: ""
    signal picked(string value, int index)

    // For tests and keyboard-free use: choose an entry by its text.
    function pick(value) {
        var i = dd.entries.indexOf(value)
        if (i >= 0 && value !== dd.current)
            dd.picked(value, i)
        return i
    }

    implicitHeight: 24
    implicitWidth: 120
    radius: 3
    opacity: enabled ? 1.0 : 0.5
    color: mouse.containsMouse && dd.enabled ? UICore.Theme.lightBackgroundColor : UICore.Theme.standardBackgroundColor
    border.width: 1
    border.color: popup.visible ? UICore.Theme.highlightColor : Qt.lighter(UICore.Theme.standardBackgroundColor, 1.5)

    UICore.Text {

        textFormat: Text.PlainText
        anchors.left: parent.left
        anchors.right: arrow.left
        anchors.leftMargin: 7
        anchors.rightMargin: 4
        anchors.verticalCenter: parent.verticalCenter
        text: dd.current !== "" ? dd.current : dd.placeholder
        color: dd.current !== "" ? UICore.Theme.textColor : UICore.Theme.disabledTextColor
        elide: Text.ElideRight
    }
    UICore.Text {
        textFormat: Text.PlainText
        id: arrow
        anchors.right: parent.right
        anchors.rightMargin: 7
        anchors.verticalCenter: parent.verticalCenter
        text: "\u25be"
        color: UICore.Theme.disabledTextColor
    }
    MouseArea {
        id: mouse
        anchors.fill: parent
        hoverEnabled: true
        onClicked: if (dd.enabled && dd.entries.length > 0) popup.open()
    }

    Popup {
        id: popup
        y: dd.height + 1
        width: Math.max(dd.width, 150)
        height: Math.min(list.contentHeight + 4, 330)
        padding: 2
        background: Rectangle {
            color: UICore.Theme.windowBackgroundColor
            border.color: Qt.lighter(UICore.Theme.standardBackgroundColor, 1.6)
        }
        ListView {
            id: list
            anchors.fill: parent
            clip: true
            model: dd.entries
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar { policy: list.contentHeight > list.height ? ScrollBar.AlwaysOn : ScrollBar.AsNeeded }
            delegate: Rectangle {
                width: ListView.view.width
                height: 22
                color: hover.containsMouse ? UICore.Theme.highlightColor
                     : (modelData === dd.current ? UICore.Theme.lightBackgroundColor : "transparent")
                UICore.Text {
                    textFormat: Text.PlainText
                    anchors.fill: parent
                    anchors.leftMargin: 8
                    anchors.rightMargin: 8
                    verticalAlignment: Text.AlignVCenter
                    text: modelData
                    elide: Text.ElideRight
                }
                MouseArea {
                    id: hover
                    anchors.fill: parent
                    hoverEnabled: true
                    onClicked: {
                        popup.close()
                        if (modelData !== dd.current)
                            dd.picked(modelData, index)
                    }
                }
            }
        }
    }
}
