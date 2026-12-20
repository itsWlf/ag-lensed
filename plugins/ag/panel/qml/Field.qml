// A row of the panel: a label, then whatever is declared inside it. Below 250 pixels the label goes above the control, so
// neither is cut short.
import QtQuick
import QtQuick.Layouts
import com.leftangle.UICore 1.0 as UICore

GridLayout {
    id: row

    property string label: ""
    property bool keyed: false
    property string tip: ""
    readonly property bool stacked: width > 0 && width < 250

    Layout.fillWidth: true
    columns: stacked ? 1 : 3
    columnSpacing: 8
    rowSpacing: 2

    UICore.Text {

        textFormat: Text.PlainText
        id: caption
        Layout.preferredWidth: row.stacked ? -1 : Math.max(78, Math.min(138, row.width * 0.36))
        Layout.fillWidth: row.stacked
        Layout.alignment: Qt.AlignVCenter
        text: row.label + (row.keyed ? "  \u25c6" : "")
        color: Qt.lighter(UICore.Theme.disabledTextColor, 1.35)
        elide: Text.ElideRight
        UICore.ToolTip {
            visible: row.tip !== "" && tipArea.containsMouse
            text: row.tip
        }
        MouseArea {
            id: tipArea
            anchors.fill: parent
            hoverEnabled: row.tip !== ""
            acceptedButtons: Qt.NoButton
        }
    }
}
