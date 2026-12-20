// A titled part of the panel that opens and closes on a click on its title.
import QtQuick
import QtQuick.Layouts
import com.leftangle.UICore 1.0 as UICore

ColumnLayout {
    id: section

    property string title: ""
    property bool open: true
    default property alias content: body.data

    spacing: 0

    Rectangle {
        Layout.fillWidth: true
        implicitHeight: 26
        color: head.containsMouse ? UICore.Theme.lightBackgroundColor : UICore.Theme.standardBackgroundColor
        UICore.Text {
            textFormat: Text.PlainText
            anchors.left: parent.left
            anchors.leftMargin: 8
            anchors.verticalCenter: parent.verticalCenter
            text: (section.open ? "\u25be  " : "\u25b8  ") + section.title
            font.bold: true
        }
        MouseArea {
            id: head
            objectName: section.objectName + "_head"
            anchors.fill: parent
            hoverEnabled: true
            onClicked: section.open = !section.open
        }
    }
    ColumnLayout {
        id: body
        visible: section.open
        Layout.fillWidth: true
        Layout.leftMargin: 10
        Layout.rightMargin: 10
        Layout.topMargin: 6
        Layout.bottomMargin: 8
        spacing: 5
    }
}
