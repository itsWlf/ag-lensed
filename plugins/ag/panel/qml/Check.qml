// A check box that shows `on` and sends `toggledTo(checked)` on a click; the binding to `on` is put back after the click,
// so a change made elsewhere (the Inspector) still shows.
import QtQuick
import com.leftangle.UICore 1.0 as UICore

UICore.RealCheckBox {
    id: box

    property bool on: false
    signal toggledTo(bool value)

    function setTo(value) {
        if (value !== box.on)
            box.toggledTo(value)
    }

    checked: on
    onClicked: {
        var v = checked
        checked = Qt.binding(function () { return box.on })
        toggledTo(v)
    }
}
