// The Lensed panel: the selected layer's Lensed effect, its Depth input, focus and depth of field, the lens library, and the
// look presets. Every value comes from backend.state, which the backend reads again on each tick; every edit goes to a
// backend slot, which applies it one write per turn and confirms it.
// objectName values let the scripted tests find, read, and press items.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Qt.labs.platform 1.1 as Platform
import com.leftangle.UICore 1.0 as UICore

Rectangle {
    id: root
    objectName: "lensedRoot"

    required property QtObject backend

    readonly property var s: backend ? backend.state : ({})
    readonly property string target: s.target || "starting"
    readonly property bool has: target === "one" || target === "several"
    readonly property color dim: Qt.lighter(UICore.Theme.disabledTextColor, 1.35)
    readonly property bool narrow: width < 300

    function val(id) { return s.values ? s.values[id] : undefined }
    function choices(id) { return s.choices && s.choices[id] ? s.choices[id] : [] }
    function shown(id) { return !s.shown || s.shown[id] !== false }
    function keyedOf(id) { return !!(s.keyed && s.keyed[id]) }
    function preset(kind) { return s.presets && s.presets[kind] ? s.presets[kind] : ({ value: "", entries: [] }) }
    function names(list) { var out = []; for (var i = 0; i < (list ? list.length : 0); ++i) out.push(list[i].name); return out }

    color: UICore.Theme.windowBackgroundColor

    ScrollView {
        id: scroll
        anchors.fill: parent
        contentWidth: availableWidth
        clip: true

        ColumnLayout {
            id: page
            width: scroll.availableWidth
            spacing: 2

            // ---------------------------------------------------------------- what the panel edits
            ColumnLayout {
                Layout.fillWidth: true
                Layout.margins: 10
                spacing: 6

                RowLayout {
                    Layout.fillWidth: true
                    UICore.Heading2 { text: "Lensed" }
                    Item { Layout.fillWidth: true }
                    UICore.Text {
                        textFormat: Text.PlainText
                        objectName: "libraryCount"
                        text: s.library && s.library.ready ? s.library.count + " lenses"
                            : (s.library && s.library.loading ? "reading the lens library\u2026" : "")
                        color: root.dim
                    }
                }
                UICore.Text {
                    textFormat: Text.PlainText
                    objectName: "targetText"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: {
                        switch (root.target) {
                        case "noProject": return "No project is open."
                        case "noLayer": return "Select a layer in the Timeline to edit its Lensed effect."
                        case "noEffect": return "\u201c" + s.layerName + "\u201d has no Lensed effect."
                        case "one": return "Lensed on \u201c" + s.layerName + "\u201d"
                        case "several": return "\u201c" + s.layerName + "\u201d has " + s.effects.length + " Lensed effects; this panel edits:"
                        default: return "Starting\u2026"
                        }
                    }
                }
                PanelButton {
                    objectName: "addButton"
                    visible: root.target === "noEffect"
                    enabled: !!s.canAdd && !s.busy
                    primary: true
                    text: "Add Lensed to this layer"
                    onClicked: backend.addEffect()
                }
                Dropdown {
                    objectName: "instancePick"
                    visible: root.target === "several"
                    Layout.fillWidth: true
                    entries: s.effects ? s.effects : []
                    current: s.effects && s.effectIndex !== undefined ? s.effects[s.effectIndex] : ""
                    onPicked: function (value, index) { backend.pickInstance(index) }
                }
                // applying, done, or failed
                Rectangle {
                    objectName: "busyBox"
                    visible: !!s.busy
                    Layout.fillWidth: true
                    implicitHeight: busyText.implicitHeight + 10
                    radius: 3
                    color: Qt.darker(UICore.Theme.highlightColor, 2.2)
                    UICore.Text {
                        textFormat: Text.PlainText
                        id: busyText
                        objectName: "busyText"
                        anchors.fill: parent
                        anchors.margins: 5
                        wrapMode: Text.Wrap
                        text: "Applying " + (s.busyText || "")
                    }
                }
                Rectangle {
                    objectName: "errorBox"
                    visible: !!s.error
                    Layout.fillWidth: true
                    implicitHeight: errRow.implicitHeight + 10
                    radius: 3
                    color: "#4a2323"
                    RowLayout {
                        id: errRow
                        anchors.fill: parent
                        anchors.margins: 5
                        UICore.Text {
                            textFormat: Text.PlainText
                            objectName: "errorText"
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            color: "#ffd0d0"
                            text: s.error || ""
                        }
                        PanelButton {
                            text: "OK"
                            onClicked: backend.dismissError()
                        }
                    }
                }
                UICore.Text {
                    textFormat: Text.PlainText
                    objectName: "noticeText"
                    visible: !s.busy && !s.error && !!s.notice
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    color: root.dim
                    text: s.notice || ""
                }
            }

            // ---------------------------------------------------------------- Depth
            Section {
                objectName: "depthSection"
                title: "Depth"
                Layout.fillWidth: true
                visible: root.has

                UICore.Text {

                    textFormat: Text.PlainText
                    objectName: "depthText"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: s.depth ? s.depth.text : "The Depth input of the selected effect."
                }
                Field {
                    label: "EXR part"
                    visible: !!(s.depth && s.depth.parts && s.depth.parts.length > 0)
                    tip: "The part (layer) of a multi-part EXR the Depth input reads; its first channel is the depth."
                    Dropdown {
                        objectName: "depthPart"
                        Layout.fillWidth: true
                        entries: s.depth && s.depth.parts ? s.depth.parts : []
                        current: s.depth ? s.depth.part : ""
                        onPicked: function (value) { backend.setDepthPart(value) }
                    }
                }
                Repeater {
                    model: backend ? backend.quickInfo.filter(function (q) { return q.section === "depth" }) : []
                    delegate: QuickRow { info: modelData }
                }

                UICore.Text { textFormat: Text.PlainText; text: "Connect the Depth input to"; color: root.dim; Layout.topMargin: 4 }
                GridLayout {
                    Layout.fillWidth: true
                    columns: root.narrow ? 1 : 3
                    columnSpacing: 6
                    rowSpacing: 5

                    UICore.Text { textFormat: Text.PlainText; text: "Footage"; color: root.dim; Layout.preferredWidth: root.narrow ? -1 : 62 }
                    Dropdown {
                        id: footagePick
                        objectName: "footagePick"
                        property int index: -1
                        Layout.fillWidth: true
                        placeholder: (s.footage && s.footage.length) ? "Choose footage" : "No footage in the project"
                        entries: root.names(s.footage)
                        current: index >= 0 && index < entries.length ? entries[index] : ""
                        onPicked: function (value, i) { index = i }
                    }
                    PanelButton {
                        objectName: "connectFootage"
                        text: "Connect"
                        enabled: footagePick.current !== "" && !s.busy
                        onClicked: backend.connectFootage(s.footage[footagePick.index].id)
                    }

                    UICore.Text { textFormat: Text.PlainText; text: "Layer"; color: root.dim; Layout.preferredWidth: root.narrow ? -1 : 62 }
                    Dropdown {
                        id: layerPick
                        objectName: "layerPick"
                        property int index: -1
                        Layout.fillWidth: true
                        placeholder: "Choose a layer"
                        entries: root.names(s.layers)
                        current: index >= 0 && index < entries.length ? entries[index] : ""
                        onPicked: function (value, i) { index = i }
                    }
                    PanelButton {
                        objectName: "connectLayer"
                        text: "Connect"
                        enabled: layerPick.current !== "" && !s.busy
                        onClicked: backend.connectLayer(s.layers[layerPick.index].id, hideLayer.checked)
                    }

                    UICore.Text { textFormat: Text.PlainText; text: "3D render"; color: root.dim; Layout.preferredWidth: root.narrow ? -1 : 62 }
                    UICore.Text {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        color: root.dim
                        text: "Depth from the camera, in Autograph 3D units"
                    }
                    PanelButton {
                        objectName: "connect3d"
                        text: "Connect"
                        enabled: !s.busy
                        onClicked: backend.connect3d(follow3d.checked)
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    UICore.RealCheckBox { id: hideLayer; objectName: "hideLayer"; checked: true }
                    UICore.Text { textFormat: Text.PlainText; text: "Hide the depth layer"; Layout.fillWidth: true; elide: Text.ElideRight }
                }
                RowLayout {
                    Layout.fillWidth: true
                    UICore.RealCheckBox { id: follow3d; objectName: "follow3d"; checked: true }
                    UICore.Text {
                        textFormat: Text.PlainText
                        text: "3D render: follow the camera and its field of view"
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                    }
                }
                PanelButton {
                    objectName: "disconnectDepth"
                    text: "Disconnect"
                    enabled: !!(s.depth && s.depth.kind !== "none" && s.depth.kind !== "missing") && !s.busy
                    onClicked: backend.disconnectDepth()
                }
            }

            // ---------------------------------------------------------------- focus and depth of field
            Section {
                objectName: "quickSection"
                title: "Focus and depth of field"
                Layout.fillWidth: true
                visible: root.has

                Repeater {
                    model: backend ? backend.quickInfo.filter(function (q) { return q.section !== "depth" }) : []
                    delegate: QuickRow { info: modelData }
                }
                UICore.Text {
                    textFormat: Text.PlainText
                    objectName: "focusNote"
                    visible: text !== ""
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    color: root.dim
                    text: s.focusNote || ""
                }
            }

            // ---------------------------------------------------------------- lens
            Section {
                objectName: "lensSection"
                title: "Lens"
                Layout.fillWidth: true

                UICore.Text {

                    textFormat: Text.PlainText
                    objectName: "lensName"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    font.bold: true
                    text: root.has && s.lens ? s.lens.name : "No Lensed effect selected"
                }
                UICore.Text {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    visible: root.has && !!s.lens
                    elide: Text.ElideMiddle
                    color: root.dim
                    text: s.lens ? s.lens.detail : ""
                }
                RowLayout {
                    Layout.fillWidth: true
                    UICore.FilterInput {
                        id: searchField
                        objectName: "lensSearch"
                        Layout.fillWidth: true
                        placeholderText: "Search name, maker, focal length, f/2\u2026"
                        onTextChanged: root.search()
                    }
                    PanelButton {
                        objectName: "customRig"
                        text: root.narrow ? "File\u2026" : "Custom rig file\u2026"
                        enabled: root.has && !s.busy
                        onClicked: rigDialog.open()
                    }
                }
                GridLayout {
                    Layout.fillWidth: true
                    columns: root.narrow ? 1 : 3
                    columnSpacing: 6
                    rowSpacing: 4
                    Dropdown {
                        id: catPick
                        objectName: "lensCategory"
                        Layout.fillWidth: true
                        entries: ["All types"].concat(s.library && s.library.filters ? s.library.filters.category : [])
                        current: "All types"
                        onPicked: function (value) { current = value; root.search() }
                    }
                    Dropdown {
                        id: usePick
                        objectName: "lensUse"
                        Layout.fillWidth: true
                        entries: ["All uses"].concat(s.library && s.library.filters ? s.library.filters.use : [])
                        current: "All uses"
                        onPicked: function (value) { current = value; root.search() }
                    }
                    Dropdown {
                        id: eraPick
                        objectName: "lensEra"
                        Layout.fillWidth: true
                        entries: ["Any era"].concat(s.library && s.library.filters ? s.library.filters.era : [])
                        current: "Any era"
                        onPicked: function (value) { current = value; root.search() }
                    }
                }
                UICore.Text {
                    textFormat: Text.PlainText
                    objectName: "lensShown"
                    color: root.dim
                    text: !s.library ? "" : !s.library.found ? "The Lensed effect's lens library was not found; add a Lensed effect to a layer."
                        : (s.library.ready ? (s.library.shown === s.library.count ? s.library.count + " lenses" : s.library.shown + " of " + s.library.count + " lenses")
                                           : "Reading the lens library\u2026")
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                }
                Rectangle {
                    Layout.fillWidth: true
                    Layout.preferredHeight: Math.max(200, Math.min(420, root.height * 0.5))
                    color: UICore.Theme.standardBackgroundColor
                    radius: 3
                    ListView {
                        id: gallery
                        objectName: "lensGallery"
                        anchors.fill: parent
                        anchors.margins: 2
                        clip: true
                        model: backend ? backend.lensRows : []
                        boundsBehavior: Flickable.StopAtBounds
                        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AlwaysOn }
                        delegate: Rectangle {
                            id: lensRow
                            readonly property bool isCurrent: root.has && s.lens && s.lens.rel === modelData.rel
                            width: ListView.view.width - 10
                            height: 62
                            color: rowMouse.containsMouse ? UICore.Theme.lightBackgroundColor
                                 : (isCurrent ? Qt.darker(UICore.Theme.highlightColor, 1.9) : "transparent")
                            border.width: isCurrent ? 1 : 0
                            border.color: UICore.Theme.highlightColor
                            Rectangle {
                                id: thumbBox
                                x: 4; y: 4
                                width: root.narrow ? 0 : 81
                                height: 54
                                visible: !root.narrow
                                color: "#101010"
                                Image {
                                    anchors.fill: parent
                                    source: modelData.thumb
                                    fillMode: Image.PreserveAspectCrop
                                    asynchronous: true
                                    sourceSize.width: 162
                                    sourceSize.height: 108
                                }
                            }
                            Column {
                                anchors.left: thumbBox.right
                                anchors.leftMargin: root.narrow ? 4 : 8
                                anchors.right: parent.right
                                anchors.rightMargin: 6
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: 1
                                UICore.Text {
                                    textFormat: Text.PlainText
                                    width: parent.width
                                    elide: Text.ElideRight
                                    font.bold: true
                                    text: modelData.name
                                }
                                UICore.Text {
                                    textFormat: Text.PlainText
                                    width: parent.width
                                    elide: Text.ElideRight
                                    text: [modelData.focal, modelData.fnum, modelData.category, modelData.year > 0 ? modelData.year : ""]
                                          .filter(function (x) { return x !== "" }).join("   ")
                                }
                                UICore.Text {
                                    textFormat: Text.PlainText
                                    width: parent.width
                                    elide: Text.ElideRight
                                    color: root.dim
                                    text: [modelData.maker, modelData.tags].filter(function (x) { return x !== "" }).join("  \u00b7  ")
                                }
                            }
                            MouseArea {
                                id: rowMouse
                                anchors.fill: parent
                                hoverEnabled: true
                                enabled: root.has && !s.busy
                                onClicked: backend.pickLens(modelData.rel)
                            }
                            UICore.ToolTip {
                                visible: rowMouse.containsMouse
                                delay: 700
                                text: modelData.type + (modelData.elements > 0 ? "\n" + modelData.elements + " elements in " + modelData.groups + " groups" : "")
                            }
                        }
                    }
                }
            }

            // ---------------------------------------------------------------- presets
            Section {
                objectName: "presetSection"
                title: "Look presets"
                Layout.fillWidth: true
                visible: root.has

                Repeater {
                    model: [
                        { kind: "barrel", label: "Barrel", tip: "The barrel's walls, finish, and wear (the effect's Barrel preset)." },
                        { kind: "contamination", label: "Contamination", tip: "Dust, scratches, smudge, haze, and drops on the front and rear elements." },
                        { kind: "build", label: "Build", tip: "The figure error of every glass surface and the rim finish, from a build quality." },
                        { kind: "wear", label: "Wear", tip: "The dust, cleaning marks, smear, and film of both elements, from a wear level." },
                        { kind: "grain", label: "Film grain", tip: "The grain of a film stock's published granularity; switches Grain on." },
                        { kind: "noise", label: "Sensor noise", tip: "The noise of a sensor's published EMVA 1288 values; switches Noise on." }
                    ]
                    delegate: Field {
                        visible: root.preset(modelData.kind).entries.length > 0
                        label: modelData.label
                        tip: modelData.tip
                        Dropdown {
                            objectName: "preset_" + modelData.kind
                            Layout.fillWidth: true
                            entries: root.preset(modelData.kind).entries
                            current: root.preset(modelData.kind).value
                            onPicked: function (value) { backend.setPreset(modelData.kind, value) }
                        }
                    }
                }
                PanelButton {
                    objectName: "resetToLens"
                    text: "Reset to lens"
                    enabled: !s.busy
                    onClicked: backend.resetToLens()
                    tip: "Sets every setting of the Sources, Lens, Flare, Contamination, and Sensor groups back to the lens's own."
                }
            }
            Item { Layout.preferredHeight: 10 }
        }
    }

    function search() {
        if (!backend)
            return
        backend.searchLenses(searchField.text,
                             catPick.current === "All types" ? "All" : catPick.current,
                             usePick.current === "All uses" ? "All" : usePick.current,
                             eraPick.current === "Any era" ? "All" : eraPick.current)
    }

    Platform.FileDialog {
        id: rigDialog
        title: "Custom rig file"
        fileMode: Platform.FileDialog.OpenFile
        nameFilters: ["Lensed rig (*.json)", "All files (*)"]
        onAccepted: backend.pickRigFile(String(file))
    }

    // One quick control: a check box, a list, or a number, after its label.
    component QuickRow: Field {
        id: qr
        property var info: ({})
        readonly property string qid: info.id || ""
        visible: root.shown(qid)
        label: info.label || ""
        keyed: root.keyedOf(qid)
        tip: info.kind === "number" && keyed ? "Keyed: an edit sets a key at the current time." : ""
        Check {
            objectName: "quick_" + qr.qid + "_check"
            visible: qr.info.kind === "bool"
            on: !!root.val(qr.qid)
            onToggledTo: function (value) { backend.setQuick(qr.qid, value) }
        }
        Item { visible: qr.info.kind === "bool"; Layout.fillWidth: true }
        Dropdown {
            objectName: "quick_" + qr.qid + "_choice"
            visible: qr.info.kind === "choice"
            Layout.fillWidth: true
            entries: root.choices(qr.qid)
            current: qr.info.kind === "choice" && root.val(qr.qid) !== undefined ? String(root.val(qr.qid)) : ""
            onPicked: function (value) { backend.setQuick(qr.qid, value) }
        }
        NumberField {
            objectName: "quick_" + qr.qid + "_number"
            visible: qr.info.kind === "number"
            Layout.fillWidth: true
            decimals: qr.info.decimals !== undefined ? qr.info.decimals : 2
            value: qr.info.kind === "number" && root.val(qr.qid) !== undefined ? Number(root.val(qr.qid)) : 0
            onCommitted: function (text) { backend.setQuick(qr.qid, text) }
        }
    }
}
