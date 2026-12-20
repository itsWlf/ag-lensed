// A number typed in a text field: shows `value` with `decimals`, and sends `committed(text)` when an edit is finished.
// While the field has the focus, the text is the user's; it shows the value again when the focus leaves.
import QtQuick
import com.leftangle.UICore 1.0 as UICore

UICore.TextLineInput {
    id: field

    property real value: 0
    property int decimals: 2
    signal committed(string text)

    function shown() {
        return Number(field.value).toFixed(field.decimals)
    }
    // For tests: type a value and finish the edit.
    function typeValue(text) {
        field.text = text
        field.committed(text)
    }

    implicitHeight: 24
    selectByMouse: true
    Component.onCompleted: text = shown()
    onValueChanged: if (!activeFocus) text = shown()
    onDecimalsChanged: if (!activeFocus) text = shown()
    onActiveFocusChanged: if (!activeFocus) text = shown()
    onEditingFinished: {
        if (text !== shown())
            committed(text)
    }
}
