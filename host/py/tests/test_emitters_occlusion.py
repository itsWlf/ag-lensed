import math

import pytest

from lensed_host import sources

IDENTITY = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
RIG = {"camera": {"sceneUnitToMm": 10.0}, "sources": {"maxEmitters": 512, "assumedDistanceMm": 1e9}}


def sphere(**extra):
    return {"path": "/l", "type": "SphereLight", "position": [0.0, 0.0, -100.0], "radius": 3.0, **extra}


def emit(light):
    return sources.emitters_from_lights([light], IDENTITY, RIG)


def test_absent_and_full_fraction_are_unchanged():
    base = emit(sphere())
    assert emit(sphere(visibleFraction=1.0)) == base
    assert emit(sphere(visibleFraction=1.5)) == base


def test_quarter_fraction_halves_the_radius_and_aims_at_the_visible_position():
    base = emit(sphere())[0]
    quarter = emit(sphere(visibleFraction=0.25, visiblePosition=[10.0, 0.0, -100.0]))[0]
    assert quarter["angularRadius"] == pytest.approx(math.asin(30.0 / quarter["distanceMm"]) * 0.5)
    assert quarter["radiance"] == base["radiance"]
    assert base["dir"][0] == 0.0 and quarter["dir"][0] > 0.0
    assert quarter["distanceMm"] == pytest.approx(math.hypot(100.0, 10.0) * 10.0)


def test_zero_fraction_gives_no_emitter():
    assert emit(sphere(visibleFraction=0.0)) == []
    assert emit(sphere(visibleFraction=-1.0)) == []


def test_distant_light_takes_only_the_fraction():
    sun = {"path": "/sun", "type": "DistantLight", "direction": [0.0, 0.0, -1.0], "angleDeg": 2.0}
    sun["direction"] = [0.0, 0.0, 1.0]
    base = emit(sun)[0]
    half = emit({**sun, "visibleFraction": 0.5, "visiblePosition": [5.0, 5.0, 5.0]})[0]
    assert half["dir"] == base["dir"]
    assert half["angularRadius"] == pytest.approx(base["angularRadius"] * math.sqrt(0.5))
