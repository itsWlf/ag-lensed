"""Channel discovery on fake channel lists for each engine preset."""

import pytest

from lensed_host import channels


def test_vray_sampler_info():
    names = [
        "R", "G", "B", "A",
        "VRaySamplerInfo.X", "VRaySamplerInfo.Y", "VRaySamplerInfo.Z",
        "VRayDiffuseFilter.R", "VRayDiffuseFilter.G", "VRayDiffuseFilter.B",
    ]
    guess = channels.guess(names, "vray")
    assert guess["position"] == ["VRaySamplerInfo.X", "VRaySamplerInfo.Y", "VRaySamplerInfo.Z"]
    assert guess["color"] == ["R", "G", "B"]


def test_vray_multipart_with_renamed_sampler_info():
    names = ["rgba/R", "rgba/G", "rgba/B", "rgba/A", "samplerInfo_pointWorld/R", "samplerInfo_pointWorld/G", "samplerInfo_pointWorld/B"]
    guess = channels.guess(names, "vray")
    assert guess["position"] == ["samplerInfo_pointWorld/R", "samplerInfo_pointWorld/G", "samplerInfo_pointWorld/B"]
    assert guess["color"] == ["rgba/R", "rgba/G", "rgba/B"]


def test_karma_p_and_cd():
    names = ["C.r", "C.g", "C.b", "C.a", "Cd.r", "Cd.g", "Cd.b", "P.x", "P.y", "P.z", "N.x", "N.y", "N.z"]
    guess = channels.guess(names, "karma")
    assert guess["position"] == ["P.x", "P.y", "P.z"]
    assert guess["color"] == ["Cd.r", "Cd.g", "Cd.b"]


def test_karma_beauty_when_no_cd():
    names = ["C.r", "C.g", "C.b", "P.x", "P.y", "P.z"]
    assert channels.guess(names, "karma")["color"] == ["C.r", "C.g", "C.b"]


def test_arnold_p():
    names = ["R", "G", "B", "A", "P.R", "P.G", "P.B", "N.R", "N.G", "N.B", "Pref.R", "Pref.G", "Pref.B"]
    guess = channels.guess(names, "arnold")
    assert guess["position"] == ["P.R", "P.G", "P.B"]
    assert guess["color"] == ["R", "G", "B"]


def test_arnold_multipart():
    names = ["rgba/R", "rgba/G", "rgba/B", "P/P.X", "P/P.Y", "P/P.Z", "N/N.X", "N/N.Y", "N/N.Z"]
    guess = channels.guess(names, "arnold")
    assert guess["position"] == ["P/P.X", "P/P.Y", "P/P.Z"]
    assert guess["color"] == ["rgba/R", "rgba/G", "rgba/B"]


def test_generic_world_position():
    names = ["beauty.red", "beauty.green", "beauty.blue", "worldPosition.x", "worldPosition.y", "worldPosition.z", "bump.x", "bump.y", "bump.z"]
    guess = channels.guess(names, "generic")
    assert guess["position"] == ["worldPosition.x", "worldPosition.y", "worldPosition.z"]
    assert guess["color"] == ["beauty.red", "beauty.green", "beauty.blue"]


def test_generic_without_position():
    guess = channels.guess(["R", "G", "B", "Z"], "generic")
    assert guess["position"] is None
    assert guess["color"] == ["R", "G", "B"]


def test_incomplete_group_is_skipped():
    guess = channels.guess(["P.x", "P.y", "Pw.x", "Pw.y", "Pw.z"], "generic")
    assert guess["position"] == ["Pw.x", "Pw.y", "Pw.z"]


def test_unknown_preset():
    with pytest.raises(ValueError):
        channels.guess(["R", "G", "B"], "renderman")
