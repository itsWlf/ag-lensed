"""Video probing and import to an EXR frame sequence, on a synthetic clip."""

import math
import shutil
from pathlib import Path

import av
import numpy as np
import pytest

from lensed_host import exr, video

FIXTURES = Path(__file__).resolve().parents[3] / "tests" / "fixtures" / "video"
WIDTH, HEIGHT = 32, 24
FPS = 24
FRAME_COUNT = 5
# 10 bit full range code values (0 to 1023) for the dark field and the bright disc, sRGB encoded.
BACKGROUND_CODE = 100
DISC_CODE = 800
DISC_RADIUS = 6


def _srgb_decode(encoded):
    """IEC 61966-2-1 sRGB EOTF, the independent formula the test checks the pipeline against."""
    e = encoded
    return e / 12.92 if e <= 0.04045 else ((e + 0.055) / 1.055) ** 2.4


def _write_synthetic_video(path, center_x_of):
    """Write a lossless 10 bit yuv444p10le clip (ffv1 in Matroska): a dark field with a bright moving disc, grayscale.

    Luma-only content (equal chroma) makes the limited range Y to RGB mapping exact regardless of the color matrix,
    so the code values below convert to float through `(code - 64) / 876` (limited range, 10 bit).
    """
    container = av.open(str(path), mode="w")
    stream = container.add_stream("ffv1", rate=FPS)
    stream.width, stream.height = WIDTH, HEIGHT
    stream.pix_fmt = "yuv444p10le"
    yy, xx = np.mgrid[0:HEIGHT, 0:WIDTH]
    mid = 512  # 10 bit chroma mid point: no color difference, so the YCbCr matrix does not matter.
    for i in range(FRAME_COUNT):
        y = np.full((HEIGHT, WIDTH), BACKGROUND_CODE, dtype=np.uint16)
        cx = center_x_of(i)
        disc = (xx - cx) ** 2 + (yy - HEIGHT / 2) ** 2 <= DISC_RADIUS**2
        y[disc] = DISC_CODE
        frame = av.VideoFrame(WIDTH, HEIGHT, format="yuv444p10le")
        frame.planes[0].update(y.tobytes())
        frame.planes[1].update(np.full((HEIGHT, WIDTH), mid, dtype=np.uint16).tobytes())
        frame.planes[2].update(np.full((HEIGHT, WIDTH), mid, dtype=np.uint16).tobytes())
        for packet in stream.encode(frame):
            container.mux(packet)
    for packet in stream.encode():
        container.mux(packet)
    container.close()


@pytest.fixture
def synthetic_video(tmp_path):
    path = tmp_path / "disc.mkv"
    _write_synthetic_video(path, lambda i: 8 + i * 3)
    return path


def test_probe_reports_size_rate_and_bit_depth(synthetic_video):
    info = video.probe(synthetic_video)
    assert (info["width"], info["height"]) == (WIDTH, HEIGHT)
    assert info["fps"] == FPS
    assert info["frameCount"] == FRAME_COUNT
    assert info["bitsPerComponent"] == 10
    assert info["pixelFormat"] == "yuv444p10le"


def test_colorspace_hint_recognizes_tagged_primaries_and_transfer():
    assert video.colorspace_hint(1, 1) == "rec709_bt1886"
    assert video.colorspace_hint(1, 13) == "srgb"
    assert video.colorspace_hint(9, 16) == "rec2020_pq"
    assert video.colorspace_hint(9, 18) == "rec2020_hlg"
    assert video.colorspace_hint(None, None) is None
    assert video.colorspace_hint(2, 2) is None


def test_decode_frames_keeps_10_bit_precision(synthetic_video):
    _, frame0 = next(video.decode_frames(synthetic_video))
    assert frame0.dtype == np.float32
    # A 10 bit source decodes through the 16 bit path: an 8 bit round trip would merge nearby 10 bit code values.
    background = frame0[0, 0, 0]
    expected = (BACKGROUND_CODE - 64) / 876.0
    assert abs(background - expected) < 1e-3


def test_import_writes_linear_exr_sequence_with_header_metadata(synthetic_video, tmp_path):
    plates = tmp_path / "plates"
    result = video.import_to_exr(synthetic_video, plates, "disc", "srgb")
    assert result["frames"] == FRAME_COUNT
    assert (result["first"], result["last"]) == (0, FRAME_COUNT - 1)
    assert result["width"] == WIDTH and result["height"] == HEIGHT

    first_path = plates / "disc" / "disc.0000.exr"
    assert first_path.is_file()
    described = exr.info(first_path)
    assert described["metadata"]["lensed:colorSpace"] == "linear Rec. 709"
    assert described["metadata"]["lensed:inputColorspaceId"] == "srgb"
    assert described["metadata"]["lensed:sourceFile"] == synthetic_video.name
    assert math.isclose(float(described["metadata"]["lensed:framesPerSecond"]), FPS)

    planes = exr.read_channels(first_path, ["R", "G", "B"])
    # The expected linear value comes from the decoder's own raw encoded sample through the independent sRGB formula,
    # which isolates the OCIO conversion (what this test checks) from ffmpeg's limited range to float mapping.
    _, decoded = next(video.decode_frames(synthetic_video, last_frame=0))
    expected_background = _srgb_decode(float(decoded[0, 0, 0]))
    expected_disc = _srgb_decode(float(decoded[HEIGHT // 2, 8, 0]))
    assert math.isclose(float(planes["R"][0, 0]), expected_background, abs_tol=1e-4)
    assert math.isclose(float(planes["R"][HEIGHT // 2, 8]), expected_disc, abs_tol=1e-4)
    # Sanity: the disc pixel is clearly brighter than the background once linearized.
    assert expected_disc > 0.5 and expected_background < 0.1


def test_import_honors_frame_range_and_reports_progress(synthetic_video, tmp_path):
    seen = []
    result = video.import_to_exr(
        synthetic_video, tmp_path / "plates", "clip", "linear_rec709",
        first_frame=1, last_frame=3, on_progress=lambda done, total: seen.append((done, total)),
    )
    assert result["frames"] == 3
    assert (result["first"], result["last"]) == (1, 3)
    assert seen == [(1, 3), (2, 3), (3, 3)]


def test_import_rejects_an_unavailable_colorspace(synthetic_video, tmp_path):
    with pytest.raises(ValueError):
        video.import_to_exr(synthetic_video, tmp_path / "plates", "disc", "not_a_space")


def test_sequence_lists_every_frame_of_a_file(synthetic_video):
    listed = video.sequence(synthetic_video)
    assert listed["frames"] == list(range(FRAME_COUNT))
    assert (listed["first"], listed["last"], listed["count"]) == (0, FRAME_COUNT - 1, FRAME_COUNT)
    assert listed["pattern"] == str(synthetic_video)
    assert listed["video"] is True and listed["fps"] == FPS
    assert (listed["width"], listed["height"]) == (WIDTH, HEIGHT)
    with pytest.raises(FileNotFoundError):
        video.sequence(synthetic_video.with_name("absent.mkv"))


def test_frame_reads_match_the_decoder_in_any_order(synthetic_video):
    decoded = {i: color_of(frame) for i, frame in video.decode_frames(synthetic_video)}
    for index in (4, 0, 2, 2, 1, 3, 0, 4):
        planes = video.frame_channels(video.Frame(synthetic_video, index, "srgb"), ["R", "G", "B"])
        got = np.stack([planes[n] for n in ("R", "G", "B")], axis=-1)
        assert got.dtype == np.float32 and got.shape == (HEIGHT, WIDTH, 3)
        assert np.allclose(got, decoded[index], atol=1e-6), f"frame {index}"
    with pytest.raises(ValueError):
        video.frame_channels(video.Frame(synthetic_video, FRAME_COUNT, "srgb"), ["R"])
    video.close_all()


def color_of(frame_rgb):
    """The frame as the direct read returns it: the decoder's encoded samples through the sRGB input space."""
    from lensed_host import color
    return color.to_scene_linear(frame_rgb, "srgb")


def test_frame_info_describes_a_linear_rgb_image(synthetic_video):
    described = video.frame_info(video.Frame(synthetic_video, 3, "linear_rec709"))
    assert (described["width"], described["height"]) == (WIDTH, HEIGHT)
    assert described["channels"] == ["R", "G", "B"] and described["encoding"] == "linear"
    assert described["colorspace"] is None and described["camera"] is None
    assert described["metadata"]["lensed:inputColorspaceId"] == "linear_rec709"
    assert described["metadata"]["lensed:sourceFrame"] == 3
    assert math.isclose(described["metadata"]["lensed:framesPerSecond"], FPS)
    assert described["video"]["frames"] == FRAME_COUNT and described["video"]["inputSpace"] == "linear_rec709"
    # An untagged file is read from the default space.
    assert video.frame_info(video.Frame(synthetic_video, 0))["video"]["inputSpace"] == video.DEFAULT_SPACE
    with pytest.raises(ValueError):
        video.frame_info(video.Frame(synthetic_video, 0, "not_a_space"))
    video.close_all()


def test_frame_channels_box_average_as_the_image_reader_does(synthetic_video, tmp_path):
    frame = video.Frame(synthetic_video, 1, "linear_rec709")
    full = video.frame_channels(frame, ["R", "G", "B"])
    # The same pixels written as an EXR and read back with the image reader's box average.
    path = tmp_path / "frame.exr"
    exr.write(path, {n: full[n] for n in ("R", "G", "B")})
    for step in (2, 5, 7):
        want = exr.read_channels(path, ["G"], step=step)["G"]
        got = video.frame_channels(frame, ["G"], step=step)["G"]
        assert got.shape == want.shape == (-(-HEIGHT // step), -(-WIDTH // step))
        assert np.allclose(got, want, atol=1e-6)
    video.close_all()


def _write_numbered_video(path, count, codec, pix_fmt, options=None, gop=12):
    """Write a clip whose frame i shows i in binary: bit b is a bright or dark vertical bar, so a lossy codec still tells the frames apart."""
    container = av.open(str(path), mode="w")
    stream = container.add_stream(codec, rate=FPS, options=options or {})
    stream.width, stream.height = 64, 32
    stream.pix_fmt = pix_fmt
    stream.gop_size = gop
    for i in range(count):
        rgb = np.zeros((32, 64, 3), dtype=np.uint8)
        for bit in range(8):
            rgb[:, bit * 8:(bit + 1) * 8] = 220 if (i >> bit) & 1 else 30
        frame = av.VideoFrame.from_ndarray(rgb, format="rgb24").reformat(format=pix_fmt)
        for packet in stream.encode(frame):
            container.mux(packet)
    for packet in stream.encode():
        container.mux(packet)
    container.close()


def _number_shown(planes):
    return sum(1 << bit for bit in range(8) if float(planes["G"][16, bit * 8 + 4]) > 0.25)


def _check_read_by_index(path, count):
    assert video.sequence(path)["count"] == count
    order = [0, 149, 73, 74, 75, 12, 11, 130, 1, 60, 61, 62, 148, 0, 36]
    for index in order:
        planes = video.frame_channels(video.Frame(path, index, "linear_rec709"), ["G"])
        assert _number_shown(planes) == index, f"asked for frame {index} of {path.name}"
    video.close_all()


@pytest.mark.parametrize("name, codec, pix_fmt, options", [
    ("long.mov", "prores_ks", "yuv422p10le", None),
    ("long.mkv", "mpeg4", "yuv420p", None),
])
def test_frames_of_a_long_clip_are_read_by_index_in_any_order(tmp_path, name, codec, pix_fmt, options):
    path = tmp_path / name
    _write_numbered_video(path, 150, codec, pix_fmt, options)
    _check_read_by_index(path, 150)


# The stored clips hold 150 numbered frames with two B-frames per group, written as _write_numbered_video writes them, with libx264 and libx265.
@pytest.mark.parametrize("name", ["numbered_h264.mp4", "numbered_hevc.mp4"])
def test_frames_of_a_stored_clip_are_read_by_index_in_any_order(tmp_path, name):
    path = tmp_path / name
    shutil.copyfile(FIXTURES / name, path)
    _check_read_by_index(path, 150)
