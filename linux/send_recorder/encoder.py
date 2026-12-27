"""Chooses a video encoder that works here, and works out how many bits to spend."""

import functools

from .gst import Gst, Pipeline, has

# Kilobits per second for 1920x1080 at 30 frames.
QUALITY = {"small": 2500, "good": 6000, "best": 12000}
AUDIO_KBPS = 160
LOWEST_KBPS = 200


def _vaapi(name):
    return lambda kbps, gop: (f"{name} name=enc rate-control=vbr target-percentage=85 bitrate={kbps} "
                              f"key-int-max={gop} target-usage=4")


ENCODERS = {
    "nvh264enc": lambda kbps, gop: f"nvh264enc name=enc bitrate={kbps} gop-size={gop}",
    "vah264enc": _vaapi("vah264enc"),
    "vah264lpenc": _vaapi("vah264lpenc"),
    "x264enc": lambda kbps, gop: (f"x264enc name=enc bitrate={kbps} key-int-max={gop} speed-preset=veryfast "
                                  "vbv-buf-capacity=2000 bframes=0"),
    "openh264enc": lambda kbps, gop: (f"openh264enc name=enc bitrate={kbps * 1000} gop-size={gop} "
                                      "rate-control=bitrate complexity=low"),
}
SOFTWARE = ("x264enc", "openh264enc")


@functools.lru_cache(maxsize=None)
def works(name):
    """Encode a few empty frames. A listed hardware encoder is not always a working one."""
    if not has(name):
        return False
    import threading
    done = threading.Event()
    test = None
    try:
        test = Pipeline(f"videotestsrc num-buffers=5 pattern=black ! video/x-raw,format=NV12,width=640,height=360,framerate=30/1"
                        f" ! {ENCODERS[name](2000, 30)} ! h264parse ! fakesink")
        test.on_eos = done.set
        test.play()
        return done.wait(4) and not test.error
    except Exception:
        return False
    finally:
        if test:
            test.stop()


def choose(hardware=True):
    for name in ENCODERS:
        if (hardware or name in SOFTWARE) and works(name):
            return name
    raise RuntimeError("No video encoder was found. Install the x264 part of GStreamer (see the README).")


def audio_encoder():
    for name, text in (("fdkaacenc", "fdkaacenc bitrate={b}"), ("avenc_aac", "avenc_aac bitrate={b}"),
                       ("voaacenc", "voaacenc bitrate={b}")):
        if has(name):
            return text.format(b=AUDIO_KBPS * 1000)
    raise RuntimeError("No AAC sound encoder was found. Install the libav part of GStreamer (see the README).")


def set_bitrate(name, element, kbps):
    element.set_property("bitrate", int(kbps * 1000 if name == "openh264enc" else kbps))


def quality_kbps(quality, width, height, fps):
    share = (width * height) / (1920 * 1080)
    return int(QUALITY[quality] * share ** 0.75 * (fps / 30) ** 0.6)


def budget_kbps(top, limit_bytes, written, elapsed, planned):
    """Bits per second that keep the file under its limit.

    Spreads what is left over the time that is left, but always keeps enough for
    another half of the planned time. A talk that runs over gets a softer picture
    and still fits, up to twice the planned length.
    """
    if not limit_bytes:
        return top
    left = limit_bytes * 0.94 - written
    seconds = max(planned - elapsed, planned / 2)
    video = left * 8 / 1000 / seconds - AUDIO_KBPS
    return int(min(top, max(LOWEST_KBPS, video)))
