"""Python sidecar for lensed: EXR and USD I/O, source extraction, exports."""

from importlib import metadata

DISTRIBUTIONS = ("numpy", "scipy", "OpenImageIO", "usd-core", "av", "opencolorio")


def library_versions():
    """Return the installed versions of the sidecar's libraries keyed by distribution name."""
    versions = {}
    for name in DISTRIBUTIONS:
        try:
            versions[name] = metadata.version(name)
        except metadata.PackageNotFoundError:
            versions[name] = None
    try:
        from pxr import Usd

        versions["pxr"] = ".".join(str(part) for part in Usd.GetVersion())
    except ImportError:
        versions["pxr"] = None
    return versions
