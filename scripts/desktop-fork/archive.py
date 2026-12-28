"""Validate native files and create one portable package for a release target."""

import argparse
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tarfile
import zipfile

from prepare import MANIFEST, verify

ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT / "electron" / "release"


def version_for(ref: str) -> str:
    if not ref.startswith("refs/tags/"):
        return json.loads((ROOT / "package.json").read_text())["version"]
    match = re.fullmatch(
        r"refs/tags/v((?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}"
        r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)", ref
    )
    if not match:
        raise ValueError("Expected a release tag like v1.2.3 or v1.2.3-rc.1")
    return match.group(1)


def check_architecture(path: Path, os_name: str, arch: str) -> None:
    with path.open("rb") as source:
        header = source.read(64)
        if os_name == "darwin":
            valid = header[:4] == b"\xcf\xfa\xed\xfe" and struct.unpack_from("<I", header, 4)[0] == {
                "x64": 0x01000007, "arm64": 0x0100000C,
            }[arch]
        elif os_name == "win32":
            source.seek(struct.unpack_from("<I", header, 60)[0])
            valid = arch == "x64" and header[:2] == b"MZ" and source.read(6) == b"PE\0\0\x64\x86"
        else:
            valid = header[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", header, 18)[0] == {
                "x64": 62, "arm64": 183,
            }[arch]
    if not valid:
        raise ValueError(f"{path} is not a {os_name}-{arch} binary")


def archive(key: str, output: Path, version: str) -> Path:
    target = MANIFEST["targets"][key]
    system, arch = target["os"], target["arch"]
    label = {"darwin": "macOS", "win32": "Windows", "linux": "Linux"}[system]
    name = f"Sable-Plus-{version}-{label}-{arch}"
    extension = ".tar.gz" if system == "linux" else ".zip"
    output.mkdir(parents=True, exist_ok=True)
    destination = (output / (name + extension)).resolve()
    if system == "darwin":
        base = RELEASE / ("mac-arm64" if arch == "arm64" else "mac") / "Sable Plus.app"
        exe = base / "Contents/MacOS/Sable Plus"
        resources = base / "Contents/Resources"
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(base)], check=True)
    else:
        dirname = "win-unpacked" if system == "win32" else (
            "linux-unpacked" if arch == "x64" else "linux-arm64-unpacked")
        base = RELEASE / dirname
        exe = base / ("Sable Plus.exe" if system == "win32" else "sable-plus")
        resources = base / "resources"
    check_architecture(exe, system, arch)
    for expected in ["app.asar", "dist/404.html", "licenses/LICENSE", "licenses/SABLE-PLUS.md"]:
        if not (resources / expected).is_file():
            raise ValueError(f"Missing {expected}")
    modules = resources / "app.asar.unpacked/dist"
    if {p.name for p in modules.glob("*.node")} != set(target["modules"]):
        raise ValueError("Incorrect set of native modules")
    for filename, digest in target["modules"].items():
        check_architecture(modules / filename, system, arch)
        # Signing for the Mac app can change the signature of a nested binary.
        if system != "darwin":
            verify(modules / filename, digest)

    destination.unlink(missing_ok=True)
    if system == "darwin":
        subprocess.run(["ditto", "-c", "-k", "--norsrc", "--keepParent", str(base),
                        str(destination)], check=True)
    elif system == "win32":
        with zipfile.ZipFile(destination, "w", compression=zipfile.ZIP_DEFLATED) as z:
            for file in sorted(base.rglob("*")):
                if file.is_file():
                    z.write(file, "Sable Plus/" + file.relative_to(base).as_posix())
    else:
        if not os.access(exe, os.X_OK):
            raise ValueError("Linux executable lacks the executable bit")
        with tarfile.open(destination, "w:gz", compresslevel=5) as tar:
            tar.add(base, arcname=name)
    if extension == ".zip":
        with zipfile.ZipFile(destination) as z:
            if z.testzip() is not None:
                raise ValueError("Corrupt ZIP")
    return destination


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=["version", *MANIFEST["targets"]])
    parser.add_argument("output", nargs="?", type=Path, default=RELEASE / "archives")
    args = parser.parse_args()
    version = version_for(os.environ.get("GITHUB_REF", ""))
    if args.target == "version":
        print(version)
    else:
        if os.environ.get("VITE_APP_VERSION", version) != version:
            sys.exit("The built application and archive versions differ")
        print(archive(args.target, args.output, version))
