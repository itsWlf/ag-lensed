// A push button with a visible frame (Autograph's own Button draws as plain text until hovered, which reads as a label in
// this panel). click() presses it from a script.
import QtQuick
import com.leftangle.UICore 1.0 as UICore

Rectangle {
    id: button

    property string text: ""
    property bool primary: false
    property string tip: ""
    readonly property bool hovered: mouse.containsMouse
    signal clicked()

    function click() {
        if (button.enabled)
            button.clicked()
    }

    implicitWidth: label.implicitWidth + 20
    implicitHeight: 24
    radius: 3
    opacity: enabled ? 1.0 : 0.45
    color: mouse.pressed ? Qt.darker(UICore.Theme.highlightColor, 1.3)
         : mouse.containsMouse ? (primary ? Qt.lighter(UICore.Theme.highlightColor, 1.15) : UICore.Theme.lightBackgroundColor)
         : (primary ? UICore.Theme.highlightColor : UICore.Theme.standardBackgroundColor)
    border.width: 1
    border.color: primary ? Qt.lighter(UICore.Theme.highlightColor, 1.2) : Qt.lighter(UICore.Theme.standardBackgroundColor, 1.7)

    UICore.Text {

        textFormat: Text.PlainText
        id: label
        anchors.centerIn: parent
        width: Math.min(implicitWidth, button.width - 12)
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
        text: button.text
        color: button.primary ? "#ffffff" : UICore.Theme.textColor
    }
    MouseArea {
        id: mouse
        anchors.fill: parent
        hoverEnabled: true
        onClicked: button.click()
    }
    UICore.ToolTip {
        visible: button.tip !== "" && mouse.containsMouse
        text: button.tip
    }
}
