"""Input color space list and round trips through OpenColorIO."""

import numpy as np
import pytest

from lensed_host import color


def test_config_loaded():
    info = color.config_info()
    assert info["source"] in ("ocio://studio-config-latest", "ocio://default")
    assert info["error"] is None


def test_input_spaces_cover_the_documented_list():
    spaces, notes = color.input_spaces()
    ids = {s["id"] for s in spaces}
    expected = {
        "srgb", "rec709_bt1886", "rec2020_pq", "rec2020_hlg",
        "logc3_awg3", "logc4_awg4", "slog3_sgamut3cine", "redlog3g10_rwg",
        "canonlog3_cinemagamut", "vlog_vgamut", "acescct", "acescg", "aces2065_1", "linear_rec709",
    }
    # Every requested space resolves against the studio config; none should be missing.
    assert expected <= ids
    assert notes == []


def test_unknown_space_is_dropped_with_a_note():
    color._CANDIDATES.append(("made_up_space", "Made Up Space", "not a real color space name"))
    try:
        spaces, notes = color.input_spaces()
        ids = {s["id"] for s in spaces}
        assert "made_up_space" not in ids
        assert any("Made Up Space" in note for note in notes)
    finally:
        color._CANDIDATES.pop()


@pytest.mark.parametrize("space_id", ["srgb", "logc3_awg3", "acescg", "linear_rec709", "rec2020_pq"])
def test_mid_gray_round_trips_through_each_space(space_id):
    gray = np.full((2, 2, 3), 0.18, dtype=np.float32)
    encoded = color.from_scene_linear(gray, space_id)
    decoded = color.to_scene_linear(encoded, space_id)
    assert np.allclose(decoded, 0.18, atol=1e-4)


def test_linear_rec709_is_the_identity():
    values = np.array([[0.01, 0.5, 2.0]], dtype=np.float32)
    assert np.allclose(color.to_scene_linear(values, "linear_rec709"), values, atol=1e-6)


def test_label_falls_back_to_the_id():
    assert color.label("srgb") == "sRGB"
    assert color.label("not_a_space") == "not_a_space"


def test_unknown_space_id_raises():
    with pytest.raises(ValueError):
        color.to_scene_linear(np.zeros((1, 1, 3), dtype=np.float32), "not_a_space")


def test_working_space_defaults_to_rec709():
    values = np.array([[0.2, 0.4, 0.6]], dtype=np.float32)
    default = color.to_scene_linear(values, "srgb")
    explicit = color.to_scene_linear(values, "srgb", working="rec709")
    assert np.array_equal(default, explicit)


def test_acescg_working_space_round_trips():
    gray = np.full((2, 2, 3), 0.18, dtype=np.float32)
    encoded = color.from_scene_linear(gray, "acescg", working="acescg")
    decoded = color.to_scene_linear(encoded, "acescg", working="acescg")
    assert np.allclose(decoded, 0.18, atol=1e-4)


def test_rec709_and_acescg_working_spaces_differ_for_a_saturated_color():
    # to_scene_linear converts in place when its input is already contiguous float32, so each call gets its own array; reusing one array across two calls would convert it twice.
    red = np.array([[1.0, 0.0, 0.0]], dtype=np.float32)
    to_rec709 = color.to_scene_linear(red.copy(), "srgb", working="rec709")
    to_acescg = color.to_scene_linear(red.copy(), "srgb", working="acescg")
    assert not np.allclose(to_rec709, to_acescg, atol=1e-3)


def test_unknown_working_space_raises():
    with pytest.raises(ValueError):
        color.to_scene_linear(np.zeros((1, 1, 3), dtype=np.float32), "srgb", working="rec2020")
