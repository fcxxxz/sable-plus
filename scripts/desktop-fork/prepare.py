"""Download pinned release inputs. Extract only known native modules, without running installers."""

import argparse
import hashlib
import json
import shutil
import subprocess
import tarfile
import tempfile
import zipfile
from pathlib import Path

MANIFEST = json.loads(Path(__file__).with_name("targets.json").read_text())


def verify(path: Path, expected: str) -> None:
    with path.open("rb") as stream:
        digest = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected:
        raise ValueError(f"Invalid SHA-256 for {path.name}")


def fetch(cache: Path, url: str, expected: str) -> Path:
    path = cache / url.rsplit("/", 1)[1]
    if not path.exists():
        with tempfile.TemporaryDirectory(dir=cache) as scratch:
            part = Path(scratch) / path.name
            subprocess.run([
                "curl", "--proto", "=https", "--proto-redir", "=https", "--retry", "4",
                "--retry-all-errors", "--max-time", "300", "--connect-timeout", "20",
                "-fsSL", url, "-o", str(part)
            ], check=True)
            verify(part, expected)
            part.replace(path)
    else:
        verify(path, expected)
    return path


def extract(archive: Path, target: dict, scratch: Path) -> None:
    modules = target["modules"]
    if target["os"] == "win32":
        program = shutil.which("7z") or shutil.which("7zz")
        if not program:
            raise RuntimeError("Install 7-Zip to extract the Windows release")
        inner = scratch / "app-64.7z"
        with inner.open("wb") as out:
            subprocess.run([program, "e", "-so", str(archive), "$PLUGINSDIR/app-64.7z"],
                           stdout=out, check=True)
        for name in modules:
            with (scratch / name).open("wb") as out:
                subprocess.run([program, "e", "-so", str(inner),
                                "resources/app.asar.unpacked/dist/" + name], stdout=out, check=True)
    elif target["os"] == "darwin":
        with zipfile.ZipFile(archive) as bundle:
            for name in modules:
                item = "Sable.app/Contents/Resources/app.asar.unpacked/dist/" + name
                with bundle.open(item) as src, (scratch / name).open("wb") as out:
                    shutil.copyfileobj(src, out)
    else:
        prefix = archive.name.removesuffix(".tar.gz") + "/resources/app.asar.unpacked/dist/"
        with tarfile.open(archive, "r|gz") as bundle:
            for entry in bundle:
                name = entry.name.removeprefix(prefix)
                if name in modules and entry.name == prefix + name and entry.isfile():
                    with bundle.extractfile(entry) as src, (scratch / name).open("wb") as out:
                        shutil.copyfileobj(src, out)
    for name, digest in modules.items():
        verify(scratch / name, digest)


def prepare(key: str, cache: Path) -> None:
    target = MANIFEST["targets"][key]
    version, electron = MANIFEST["upstream"], MANIFEST["electron"]
    cache.mkdir(parents=True, exist_ok=True)
    archive = fetch(cache, f"https://git.sable.moe/SableClient/sable-next/releases/download/v{version}/"
                    + target["archive"], target["sha256"])
    runtime = f"electron-v{electron}-{target['os']}-{target['arch']}.zip"
    fetch(cache, f"https://github.com/electron/electron/releases/download/v{electron}/{runtime}",
          target["electronSha256"])
    dest = cache / "native" / key
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=cache) as scratch:
        extract(archive, target, Path(scratch))
        for name in target["modules"]:
            (Path(scratch) / name).replace(dest / name)
    print(f"Verified {archive.name}, {runtime}, and {len(target['modules'])} native modules")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=MANIFEST["targets"])
    parser.add_argument("cache", type=Path, nargs="?", default=Path(".desktop-cache"))
    args = parser.parse_args()
    prepare(args.target, args.cache.resolve())
