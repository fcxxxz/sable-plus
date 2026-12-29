"""Archive a release build after checking its machine type. Requires Python 3.11+."""
import argparse
from hashlib import sha256
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parent
NAME = "Sable Plus Native"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
LICENSE = ROOT.parent / "LICENSE"


def validate_header(path, target):
    with path.open("rb") as binary:
        header = binary.read(64)
        if target == "windows-x64":
            if header[:2] == b"MZ":
                binary.seek(struct.unpack_from("<I", header, 60)[0])
                if binary.read(6) == b"PE\0\0\x64\x86":
                    return
        else:
            cpu = {"macos-arm64": 0x100000C, "macos-x64": 0x1000007}[target]
            if header[:8] == struct.pack("<II", 0xFEEDFACF, cpu):
                return
    raise ValueError(f"Expected a {target} executable")


def mac_bundle(work, binary):
    app = work / (NAME + ".app")
    contents = app / "Contents"
    executable = contents / "MacOS" / "sable-plus-native"
    resources = contents / "Resources"
    resources.mkdir(parents=True)
    executable.parent.mkdir()
    shutil.copy2(binary, executable)
    executable.chmod(0o755)
    shutil.copyfile(ROOT.parent / "src-tauri/icons/icon.icns", resources / "AppIcon.icns")
    shutil.copyfile(LICENSE, resources / "LICENSE")
    shutil.copyfile(ROOT / "syntax-licenses.txt", resources / "syntax-licenses.txt")
    info = {
        "CFBundleName": NAME,
        "CFBundleDisplayName": NAME,
        "CFBundleIdentifier": "io.github.fcxxxz.sable-plus-native",
        "CFBundleExecutable": executable.name,
        "CFBundlePackageType": "APPL",
        "CFBundleIconFile": "AppIcon",
        "CFBundleShortVersionString": VERSION.split("-")[0],
        "CFBundleVersion": VERSION.split("-")[0],
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
    subprocess.run(["codesign", "--verify", "--strict", app], check=True)
    return executable


def package(binary, target, dest):
    validate_header(binary, target)
    dest.mkdir(parents=True, exist_ok=True)
    stem = f"Sable-Plus-Native-{VERSION}-{target}"
    archive = dest / (stem + ".zip")
    with tempfile.TemporaryDirectory(dir=dest) as directory:
        work = Path(directory)
        if target == "windows-x64":
            exe = work / (NAME + ".exe")
            shutil.copyfile(binary, exe)
            shutil.copyfile(LICENSE, work / "LICENSE")
            shutil.copyfile(ROOT / "syntax-licenses.txt", work / "syntax-licenses.txt")
        else:
            exe = mac_bundle(work, binary)
        staged = work / archive.name
        with zipfile.ZipFile(staged, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as output:
            for path in sorted(work.rglob("*")):
                if path.is_file() and path != staged:
                    output.write(path, path.relative_to(work).as_posix())
        with zipfile.ZipFile(staged) as check:
            if check.testzip() is not None:
                raise ValueError("Damaged archive")
            member = check.getinfo(exe.relative_to(work).as_posix())
            if target != "windows-x64" and (member.external_attr >> 16) & 0o111 == 0:
                raise ValueError("Executable bit lost")
            if check.read(member) != exe.read_bytes():
                raise ValueError("Unexpected executable content")
        staged.replace(archive)
    digest = sha256(archive.read_bytes()).hexdigest()
    # Binary output keeps LF on Windows so shasum on macOS accepts the filename.
    archive.with_suffix(".zip.sha256").write_bytes(f"{digest}  {archive.name}\n".encode("ascii"))
    print(archive)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=["macos-arm64", "macos-x64", "windows-x64"])
    parser.add_argument("binary", type=Path)
    parser.add_argument("--dest", type=Path, default=ROOT / "target/artifacts")
    args = parser.parse_args()
    package(args.binary, args.target, args.dest)
