# Depth split and depth fill: build depth layers with filled backgrounds from one plate with a depth channel, out of stock Nuke nodes, and wire them to a Lensed node's Separate layers inputs.
# The plate is cut at one or two split depths.
# Each layer behind the nearest is extended behind the layers in front of it by a cascade of blurs of its own pixels, so the lens sees color and depth behind a foreground edge.
# Run in Nuke with the plate selected, or with the Lensed node selected to use its Source: import lensed_depth_split, then lensed_depth_split.create() for the split or lensed_depth_split.create_fill() for the fill.

import nuke

# Blur sizes of the extension cascade, in pixels, smallest first.
EXTEND_SIZES = (3, 6, 12, 24, 48, 96, 192, 384)
CTL = "LensedDepthSplit"


def _ctl(layers):
    n = nuke.nodes.NoOp(name=CTL)
    name = n.name()
    tab = nuke.Tab_Knob("split", "Depth split")
    n.addKnob(tab)
    s1 = nuke.Double_Knob("split1", "Split 1")
    s1.setTooltip("Sets the depth value between layer 1 and layer 2, in the depth channel's own values.")
    n.addKnob(s1)
    s2 = nuke.Double_Knob("split2", "Split 2")
    s2.setTooltip("Sets the depth value between layer 2 and layer 3, in the depth channel's own values.")
    s2.setVisible(layers == 3)
    n.addKnob(s2)
    inv = nuke.Boolean_Knob("inverse", "Inverse depth")
    inv.setTooltip("Reads larger depth values as nearer.")
    n.addKnob(inv)
    grow = nuke.Double_Knob("grow", "Edge grow (px)")
    grow.setTooltip("Grows each nearer layer's matte over the mixed pixels of its edge.")
    grow.setRange(0, 4)
    grow.setValue(1)
    n.addKnob(grow)
    reach = nuke.Double_Knob("reach", "Reach (px)")
    reach.setTooltip("Sets how far the middle layer extends behind the nearest layer.")
    reach.setRange(0, 200)
    reach.setValue(48)
    reach.setVisible(layers == 3)
    n.addKnob(reach)
    return n, name


def _near_matte(plate, ctl, split):
    # Alpha is 1 where the pixel is nearer than the split.
    # A depth of 0 or less counts as far while Inverse depth is off.
    e = nuke.nodes.Expression(inputs=[plate])
    e["expr3"].setValue("%s.inverse ? (depth.Z > %s.%s) : (depth.Z > 0 && depth.Z < %s.%s)" % (ctl, ctl, split, ctl, split))
    return e


def _dilate(node, expression):
    d = nuke.nodes.Dilate(inputs=[node])
    d["channels"].setValue("alpha")
    d["size"].setExpression(expression)
    return d


def _with_alpha(color, matte):
    return nuke.nodes.Copy(inputs=[color, matte], from0="rgba.alpha", to0="rgba.alpha")


def _extend(color, mask):
    # Spreads the pixels of `color` under `mask` over the rest of the frame.
    # Each blur of the premultiplied image goes under the sharper ones, and the result is divided by its alpha.
    p = nuke.nodes.Premult(inputs=[_with_alpha(color, mask)])
    acc = p
    for s in EXTEND_SIZES:
        b = nuke.nodes.Blur(inputs=[p], size=s)
        b["channels"].setValue("rgba")
        acc = nuke.nodes.Merge2(inputs=[acc, b], operation="under")
    return nuke.nodes.Unpremult(inputs=[acc])


def _depth_rgb(plate):
    # The plate's depth in red, green, and blue, so the color nodes carry it.
    e = nuke.nodes.Expression(inputs=[plate])
    for k in ("expr0", "expr1", "expr2"):
        e[k].setValue("depth.Z")
    return e


def _depth_out(node, name):
    # A depth output holds its depth in red and in depth.Z, the channels the Lensed depth inputs read.
    c = nuke.nodes.Copy(inputs=[node, node], from0="rgba.red", to0="depth.Z")
    return nuke.nodes.Dot(inputs=[c], name=name, label=name)


def _color_out(color, alpha, name):
    # A color output is premultiplied by its layer's alpha.
    p = nuke.nodes.Premult(inputs=[_with_alpha(color, alpha)])
    return nuke.nodes.Dot(inputs=[p], name=name, label=name)


def _opaque(node):
    e = nuke.nodes.Expression(inputs=[node])
    e["expr3"].setValue("1")
    return e


def _plate_bbox(outputs, plate):
    # Gives every output the plate's bounding box, the one size the Lensed node reads its layers at.
    for dot in outputs.values():
        dot.setInput(0, nuke.nodes.CopyBBox(inputs=[dot.input(0), plate]))
    return outputs


def build(plate, layers=2):
    """Builds the layer nodes from `plate` (RGBA with depth.Z) and returns (control node, {input name: node})."""
    layers = 3 if int(layers) >= 3 else 2
    ctl_node, ctl = _ctl(layers)
    depth = _depth_rgb(plate)
    grow = "%s.grow" % ctl
    out = {}

    # Layer 1: the plate under the grown matte of the pixels nearer than split 1.
    # Its depth is the near depth extended over the grown edge.
    m1 = _near_matte(plate, ctl, "split1")
    m1_grown = _dilate(m1, grow)
    out["Layer1"] = _color_out(plate, m1_grown, "Layer1_out")
    out["Layer1_depth"] = _depth_out(_extend(depth, m1), "Layer1_depth_out")

    # The pixels behind layer 1, clear of its edge by one more pixel.
    m1_wide = _dilate(m1, "%s.grow + 1" % ctl)
    behind1 = nuke.nodes.Invert(inputs=[m1_wide])
    behind1["channels"].setValue("alpha")

    if layers == 2:
        out["Layer2"] = nuke.nodes.Dot(inputs=[_opaque(_extend(plate, behind1))], name="Layer2_out", label="Layer2_out")
        out["Layer2_depth"] = _depth_out(_extend(depth, behind1), "Layer2_depth_out")
        return ctl_node, _plate_bbox(out, plate)

    # Layer 2: the pixels between the splits, extended behind layer 1 as far as Reach.
    m2 = _near_matte(plate, ctl, "split2")
    own2 = nuke.nodes.Merge2(inputs=[m2, m1_wide], operation="stencil")
    m2_grown = _dilate(m2, grow)
    near2 = _dilate(own2, "%s.reach" % ctl)
    alpha2 = nuke.nodes.Merge2(inputs=[m2_grown, near2], operation="mask")
    out["Layer2"] = _color_out(_extend(plate, own2), alpha2, "Layer2_out")
    out["Layer2_depth"] = _depth_out(_extend(depth, own2), "Layer2_depth_out")

    # Layer 3: the pixels behind split 2, extended over the whole frame.
    m2_wide = _dilate(m2, "%s.grow + 1" % ctl)
    behind2 = nuke.nodes.Invert(inputs=[m2_wide])
    behind2["channels"].setValue("alpha")
    out["Layer3"] = nuke.nodes.Dot(inputs=[_opaque(_extend(plate, behind2))], name="Layer3_out", label="Layer3_out")
    out["Layer3_depth"] = _depth_out(_extend(depth, behind2), "Layer3_depth_out")
    return ctl_node, _plate_bbox(out, plate)


def connect(group, outputs):
    """Turns Separate layers on in the Lensed node `group` and connects `outputs` to its layer inputs by name."""
    count = len(outputs) // 2
    group["depth_layers_on"].setValue(True)
    group["depth_layers"].setValue(count)
    missing = []
    for name, node in outputs.items():
        inner = group.node(name)
        if inner is None:
            missing.append(name)
            continue
        group.setInput(int(inner["number"].value()), node)
    return missing


def create(layers=2):
    """Builds the split for the selected plate, or for the selected Lensed node's Source, and connects it to that Lensed node."""
    sel = nuke.selectedNodes()
    group = next((n for n in sel if n.knob("depth_layers_on") is not None), None)
    plate = next((n for n in sel if n is not group), None)
    if plate is None and group is not None:
        plate = group.input(0)
    if plate is None:
        nuke.message("Depth split: select the plate, or a Lensed node with a Source.")
        return None
    if "depth.Z" not in plate.channels():
        nuke.message("Depth split: the plate has no depth.Z channel.")
        return None
    ctl_node, outputs = build(plate, layers)
    if group is not None:
        if group.knob("depth_inverse") is not None:
            ctl_node["inverse"].setValue(bool(group["depth_inverse"].value()))
        missing = connect(group, outputs)
        if missing:
            nuke.message("Depth split: the Lensed node has no input named %s." % ", ".join(missing))
    return ctl_node


# Depth fill: the same two inputs with no split depth.
# Layer 1 is the whole plate, and layer 2 holds a band of far color and depth behind every depth edge.
FILL_CTL = "LensedDepthFill"


def _fill_ctl():
    n = nuke.nodes.NoOp(name=FILL_CTL)
    n.addKnob(nuke.Tab_Knob("fill", "Depth fill"))
    radius = nuke.Double_Knob("radius", "Radius (px)")
    radius.setTooltip("Sets how far behind a foreground edge the fill reaches.")
    radius.setRange(1, 200)
    radius.setValue(32)
    n.addKnob(radius)
    tol = nuke.Double_Knob("tolerance", "Edge tolerance")
    tol.setTooltip("Sets the share by which neighboring depths differ at an edge.")
    tol.setRange(0.01, 0.5)
    tol.setValue(0.1)
    n.addKnob(tol)
    grow = nuke.Double_Knob("grow", "Edge grow (px)")
    grow.setTooltip("Moves the mixed pixels of each edge to the near depth.")
    grow.setRange(0, 4)
    grow.setValue(1)
    n.addKnob(grow)
    inv = nuke.Boolean_Knob("inverse", "Inverse depth")
    inv.setTooltip("Reads larger depth values as nearer.")
    n.addKnob(inv)
    return n, n.name()


def _rgb_filter(node, expression):
    # A maximum filter of red, green, and blue for a positive size and a minimum filter for a negative one.
    d = nuke.nodes.Dilate(inputs=[node])
    d["channels"].setValue("rgb")
    d["size"].setExpression(expression)
    return d


def _red_to(base, source, channel):
    return nuke.nodes.Copy(inputs=[base, source], from0="rgba.red", to0=channel)


def _from_inverse(node, ctl):
    # Inverse depth back to the plate's depth values, with 1e10 for infinity.
    e = nuke.nodes.Expression(inputs=[node])
    for k in ("expr0", "expr1", "expr2"):
        e[k].setValue("%s.inverse ? r : (r > 1e-10 ? 1 / r : 1e10)" % ctl)
    return e


def build_fill(plate):
    """Builds the plate and fill band layers from `plate` (RGBA with depth.Z) and returns (control node, {input name: node})."""
    ctl_node, ctl = _fill_ctl()
    out = {}

    # Inverse depth in red, green, and blue, 0 at infinity.
    q = nuke.nodes.Expression(inputs=[plate])
    for k in ("expr0", "expr1", "expr2"):
        q[k].setValue("%s.inverse ? depth.Z : (depth.Z > 0 ? 1 / depth.Z : 0)" % ctl)

    # Red is the pixel's inverse depth, green the nearest and blue the farthest of its 3 by 3 neighbors.
    # A near edge pixel is on the near side of a jump over the tolerance.
    packed = _red_to(_red_to(q, _rgb_filter(q, "1"), "rgba.green"), _rgb_filter(q, "-1"), "rgba.blue")
    near_edge = nuke.nodes.Expression(inputs=[packed])
    near_edge["expr3"].setValue("g > 0 && (g - b) > %s.tolerance * g && r > (g + b) / 2" % ctl)

    # The band: pixels within Radius of a near edge pixel that are nearer than the farthest depth within Radius.
    rim = _dilate(near_edge, "%s.radius" % ctl)
    far = _rgb_filter(q, "-%s.radius" % ctl)
    band = nuke.nodes.Expression(inputs=[_red_to(rim, far, "rgba.green")])
    band["expr3"].setValue("a > 0 && g < r * (1 - %s.tolerance)" % ctl)
    band_wide = _dilate(band, "%s.grow + 1" % ctl)

    # The fill's samples: pixels outside the band that are the farthest within twice Radius, to the tolerance.
    far2 = _rgb_filter(q, "-2 * %s.radius" % ctl)
    keep = nuke.nodes.Expression(inputs=[_red_to(band_wide, far2, "rgba.blue")])
    keep["expr3"].setValue("a == 0 && r <= b * (1 + %s.tolerance)" % ctl)

    # Layer 1: the plate, with each pixel at the nearest depth within Edge grow.
    out["Layer1"] = nuke.nodes.Dot(inputs=[plate], name="Layer1_out", label="Layer1_out")
    out["Layer1_depth"] = _depth_out(_from_inverse(_rgb_filter(q, "%s.grow" % ctl), ctl), "Layer1_depth_out")

    # Layer 2: color and inverse depth of the pixels outside the band, spread into it.
    # The layer covers the band where its depth is farther than the plate's by half the tolerance.
    fill_q = _extend(q, keep)
    both = _red_to(_with_alpha(fill_q, band_wide), q, "rgba.green")
    alpha2 = nuke.nodes.Expression(inputs=[both])
    alpha2["expr3"].setValue("a > 0 && r < g * (1 - %s.tolerance / 2)" % ctl)
    out["Layer2"] = _color_out(_extend(plate, keep), alpha2, "Layer2_out")
    out["Layer2_depth"] = _depth_out(_from_inverse(fill_q, ctl), "Layer2_depth_out")
    return ctl_node, _plate_bbox(out, plate)


def create_fill():
    """Builds the fill for the selected plate, or for the selected Lensed node's Source, and connects it to that Lensed node."""
    sel = nuke.selectedNodes()
    group = next((n for n in sel if n.knob("depth_layers_on") is not None), None)
    plate = next((n for n in sel if n is not group), None)
    if plate is None and group is not None:
        plate = group.input(0)
    if plate is None:
        nuke.message("Depth fill: select the plate, or a Lensed node with a Source.")
        return None
    if "depth.Z" not in plate.channels():
        nuke.message("Depth fill: the plate has no depth.Z channel.")
        return None
    ctl_node, outputs = build_fill(plate)
    if group is not None:
        if group.knob("depth_inverse") is not None:
            ctl_node["inverse"].setValue(bool(group["depth_inverse"].value()))
        missing = connect(group, outputs)
        if missing:
            nuke.message("Depth fill: the Lensed node has no input named %s." % ", ".join(missing))
    return ctl_node
