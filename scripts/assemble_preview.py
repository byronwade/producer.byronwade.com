"""Build a private Windows preview in a new folder, with no operator data.

Example
    python scripts/assemble_preview.py seed --base PATH --python-zip PATH --dest PATH
    python scripts/assemble_preview.py build --binaries PATH --dest PATH
    python scripts/assemble_preview.py check --dest PATH
    python scripts/assemble_preview.py archive --dest PATH --output PATH
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import os
import tempfile
from pathlib import Path, PurePosixPath
import shutil
import zipfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
PYTHON_SHA = "52b9775fe08eb7344068fb2ea161482cd78fdccbbe921603271cd60aaaec5964"
HASH_FILE = "checksums.sha256"
# Every program that crates/studio-app/src/tool_jobs starts.
TOOLS = ["media-tools.exe", "media-deliver.exe", "media-transcript.exe", "media-captions.exe", "media-textedit.exe", "media-color.exe", "media-voice.exe", "media-sync.exe", "media-steady.exe", "media-reframe.exe", "media-speakers.exe", "media-proxy.exe", "media-thumbs.exe", "media-interchange.exe", "media-music.exe", "media-library.exe", "media-check.exe", "media-assemble.exe", "media-notes.exe", "media-master.exe", "bloodshot-qa.exe"]


def fail(message):
    raise ValueError(message)


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def stage(source, destination, expected=None):
    digest = sha(source)
    if expected is not None and digest != expected:
        fail(f"Input changed: {source.name}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with source.open("rb") as input_file, destination.open("xb") as output_file:
        shutil.copyfileobj(input_file, output_file, 1024**2)
    if sha(destination) != digest:
        fail(f"Copy changed: {destination.name}")
    return digest


def manifest(folder):
    values = {}
    if not (folder / HASH_FILE).is_file():
        fail(
            "Assembly is incomplete. Wait for the verified file list before continuing."
        )
    for line in (folder / HASH_FILE).read_text(encoding="utf-8-sig").splitlines():
        digest, relative = line.split("  ", 1)
        parts = PurePosixPath(relative)
        if (
            parts.is_absolute()
            or ".." in parts.parts
            or "\\" in relative
            or ":" in relative
            or relative in values
            or not (folder / relative).resolve().is_relative_to(folder.resolve())
        ):
            fail("Invalid path in runtime manifest.")
        if len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest):
            fail("Invalid digest.")
        values[relative] = digest
    return values


def home_needles(home=None):
    home = str(home or Path.home())
    if len(home) < 6:
        fail("The home folder is too short to search for.")
    forms = {home, home.replace("\\", "/"), home.replace("\\", "\\\\")}
    # Upper and lower case mean the same folder on Windows. UTF-16 keeps the same letters.
    needles = tuple({form.lower().encode(kind) for form in forms for kind in ("utf-8", "utf-16-le")})
    return needles, max(map(len, needles))


def personal_paths(file, home=None, *, _needles=None):
    """True when a file names the home folder of the person who built it."""
    needles, longest = _needles if _needles is not None else home_needles(home)
    tail = b""
    with file.open("rb") as stream:
        while block := stream.read(4 * 1024**2):
            window = (tail + block).lower()
            if any(needle in window for needle in needles):
                return True
            tail = (tail + block)[-longest:]
    return False


def clean_files(folder):
    for path in sorted(folder.rglob("*")):
        name = path.relative_to(folder).as_posix()
        if path.is_symlink() or (hasattr(path, "is_junction") and path.is_junction()):
            fail("Preview cannot contain linked folders or files.")
        if path.is_dir():
            continue
        if (
            set(path.relative_to(folder).parts).intersection(
                {
                    "target",
                    "productions",
                    "recordings",
                    "__pycache__",
                    ".git",
                    "Codex",
                    "Library",
                }
            )
            or path.suffix in {".lcs", ".dpapi", ".lnk", ".pyc", ".tmp"}
            or name.startswith("phase6-")
            or path.name == "auth.json"
        ):
            fail(f"Personal or temporary data in preview: {name}")
        if name != HASH_FILE:
            yield name, path


def seed(base, python_zip, dest):
    if dest.exists():
        fail("Use a new directory for each build.")
    if sha(python_zip) != PYTHON_SHA:
        fail("Expected the official CPython 3.14.11 x64 embeddable archive.")
    old = manifest(base)
    required = [
        "obs-runtime/bin/64bit/obs.dll",
        "obs-runtime/core/obs-x264/obs-x264.dll",
        "obs-ffmpeg-mux.exe",
    ]
    if any(f not in old for f in required):
        fail("Base package is missing OBS.")
    converters = {}
    for tool in ["ffmpeg", "ffprobe"]:
        name = tool + ".exe"
        source = shutil.which(name)
        if not source:
            fail(f"Install FFmpeg and ffprobe first. Missing {name}.")
        converters[name] = Path(source).resolve(strict=True)
    base_ff = converters["ffmpeg.exe"].parent.parent
    if not (base_ff / "LICENSE").is_file() or not (base_ff / "README.txt").is_file():
        fail("Use an intact FFmpeg Windows build with its license and README.")
    dest.mkdir(parents=True)
    for key, digest in old.items():
        if key.startswith("obs-runtime/") or key == "obs-ffmpeg-mux.exe" or key == "vcruntime140_1.dll":
            stage(base / key, dest / key, digest)
    if not (dest / "obs-runtime/bin/64bit/obs-ffmpeg-mux.exe").is_file() and (dest / "obs-ffmpeg-mux.exe").is_file():
        stage(dest / "obs-ffmpeg-mux.exe", dest / "obs-runtime/bin/64bit/obs-ffmpeg-mux.exe")
    if not (dest / "vcruntime140_1.dll").is_file():
        vc_sys = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "vcruntime140_1.dll"
        if vc_sys.is_file():
            stage(vc_sys, dest / "vcruntime140_1.dll")
    with zipfile.ZipFile(python_zip) as archive:
        for info in archive.infolist():
            if (
                PurePosixPath(info.filename).name != info.filename
                or ":" in info.filename
                or "\\" in info.filename
            ):
                fail("Unexpected Python archive path.")
            path = dest / "bin" / "python" / info.filename
            path.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(info) as stream, path.open("xb") as out:
                shutil.copyfileobj(stream, out, 1024**2)
    for name, src in converters.items():
        stage(src, dest / "bin" / name)
    stage(base_ff / "LICENSE", dest / "licenses" / "FFmpeg-GPL.txt")
    stage(base_ff / "README.txt", dest / "licenses" / "FFmpeg-README.txt")
    print("Runtime verified", base_ff.name, flush=True)


def build(binaries, dest):
    if (
        not (dest / "bin/python/python.exe").is_file()
        or not (dest / "obs-runtime/bin/64bit/obs.dll").is_file()
    ):
        fail("Prepare the runtime before adding application files.")
    for key in ["producer.exe", "producer-mcp.exe"]:
        stage(binaries / key, dest / key)
    for key in TOOLS:
        stage(binaries / key, dest / "bin" / key)
    for key in [
        "LICENSE",
        "CREDITS.md",
        "THIRD_PARTY_NOTICES.md",
        "scripts/producer_worker.py",
        "scripts/studio_movie.py",
        "scripts/studio_movie_exchange.py",
    ]:
        stage(ROOT / key, dest / key)
    stage(ROOT / "crates/studio-app/icons/icon.ico", dest / "producer.ico")
    stage(ROOT / "docs/Windows-preview.md", dest / "README.md")
    if (ROOT / "docs/Feature-tracker.md").is_file():
        stage(ROOT / "docs/Feature-tracker.md", dest / "Feature-tracker.md")
    write_manifest(dest)
    check(dest)


def publish(source, destination):
    # Publish only fully closed and verified files. Never overwrite a previous
    # manifest or distribution in a concurrent build. Temp files share a volume.
    if os.name == "nt":
        source.rename(destination)
    else:
        os.link(source, destination)
        source.unlink()


def write_manifest(dest):
    if (dest / HASH_FILE).exists():
        fail("Use a new folder for the build.")
    files = list(clean_files(dest))
    workers = min(8, max(2, os.cpu_count() or 2))
    with ThreadPoolExecutor(max_workers=workers) as pool:
        digests = list(pool.map(sha, (p for _, p in files)))
    # Keep the unpublished list out of the package tree while hashing files.
    with tempfile.TemporaryDirectory(
        dir=dest.parent, prefix="studio-manifest-"
    ) as scratch:
        staging = Path(scratch) / HASH_FILE
        with staging.open("x", encoding="utf8", newline="\n") as f:
            for (name, _), digest in zip(files, digests):
                f.write(f"{digest}  {name}\n")
            f.flush()
            os.fsync(f.fileno())
        publish(staging, dest / HASH_FILE)


def check(dest):
    paths = manifest(dest)
    files = list(clean_files(dest))
    needles = home_needles()
    workers = min(8, max(2, os.cpu_count() or 2))

    def inspect_one(item):
        key, p = item
        return key, sha(p), personal_paths(p, _needles=needles)

    with ThreadPoolExecutor(max_workers=workers) as pool:
        results = list(pool.map(inspect_one, files))
    actual = {key: digest for key, digest, _ in results}
    if paths != actual or len(paths) < 2300:
        fail("An installed file is missing, changed, or unexpected.")
    named = [key for key, _, has_home in results if has_home]
    if named:
        fail("Your home folder is named inside: " + ", ".join(named[:5]) + ". Build with scripts/build_release.py.")
    for key in [
        "bin/python/python.exe",
        "bin/python/LICENSE.txt",
        "bin/ffmpeg.exe",
        "bin/ffprobe.exe",
        *("bin/" + name for name in TOOLS),
        "scripts/studio_movie.py",
        "scripts/studio_movie_exchange.py",
        "obs-ffmpeg-mux.exe",
        "obs-runtime/bin/64bit/obs-ffmpeg-mux.exe",
        "vcruntime140_1.dll",
        "producer.exe",
        "producer-mcp.exe",
        "CREDITS.md",
        "README.md",
    ]:
        if not (dest / key).is_file():
            fail(f"Package incomplete: {key}")
    print("Verified", len(paths), "files", paths["producer.exe"], flush=True)


def archive(dest, output):
    check(dest)
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8-sig"))[
        "workspace"
    ]["package"]["version"]
    prefix = f"Producer-v{version}-win64"
    if output.resolve().is_relative_to(dest.resolve()):
        fail("Choose a folder outside the application for the ZIP.")
    final = output / (prefix + ".zip")
    with tempfile.TemporaryDirectory(dir=output, prefix="studio-pack-") as scratch:
        stage_zip(dest, Path(scratch) / final.name, final, prefix)


def stage_zip(dest, zip_path, final, prefix):
    receipt = final.with_suffix(".zip.sha256")
    if final.exists() or receipt.exists():
        fail("There is already a download for this version.")
    with zipfile.ZipFile(
        zip_path, "x", zipfile.ZIP_DEFLATED, compresslevel=3, allowZip64=True
    ) as package:
        for name, src in clean_files(dest):
            package.write(src, f"{prefix}/{name}")
        package.write(dest / HASH_FILE, f"{prefix}/{HASH_FILE}")
    with zipfile.ZipFile(zip_path) as package:
        paths = manifest(dest)
        paths[HASH_FILE] = sha(dest / HASH_FILE)
        if len(package.namelist()) != len(paths):
            fail("Archive file count changed.")
        for rel, digest in paths.items():
            with package.open(f"{prefix}/{rel}") as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
                    fail(f"Archive verification failed: {rel}")
    with zip_path.with_suffix(".zip.sha256").open(
        "x", encoding="utf-8", newline="\n"
    ) as f:
        f.write(f"{sha(zip_path)}  {zip_path.name}\n")
    publish(zip_path, final)
    publish(zip_path.with_suffix(".zip.sha256"), receipt)
    print(
        "Verified archive",
        final.name,
        len(paths),
        final.stat().st_size,
        flush=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["seed", "build", "check", "archive"])
    for opt in ["base", "python-zip", "binaries", "dest", "output"]:
        parser.add_argument("--" + opt, type=Path, required=opt == "dest")
    args = parser.parse_args()
    if args.action == "seed":
        seed(args.base, args.python_zip, args.dest)
    if args.action == "build":
        build(args.binaries, args.dest)
    if args.action == "check":
        check(args.dest)
    if args.action == "archive":
        archive(args.dest, args.output)
