"""Check a portable Windows package. Nothing here changes the package it is given.

    python scripts/verify_build.py compare   --a FOLDER --b FOLDER [--out NEW_FILE]
    python scripts/verify_build.py files     --package FOLDER --manifest FILE
    python scripts/verify_build.py scan      --package FOLDER --source FOLDER [--word TEXT]
    python scripts/verify_build.py libraries --package FOLDER
    python scripts/verify_build.py run       --package FOLDER --scratch NEW_FOLDER [--hide FOLDER] [--window]
    python scripts/verify_build.py test

"run" copies the package, hides development tools and uses a scratch library with
simulated capture. It never opens a camera, a microphone or the person's own library.
See docs/Building.md.
"""

from __future__ import annotations

import argparse
from contextlib import contextmanager, suppress
import ctypes
from ctypes import wintypes
import io
import json
import os
from pathlib import Path
import random
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import unittest.mock
import urllib.parse
import urllib.request
import zipfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_manifest as made  # noqa: E402
from build_manifest import BuildError, NO_WINDOW, Pe, capture, component_of, files, require, sha, write_new  # noqa: E402

PROGRAM = "logiccut-studio.exe"
HTTP = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def app_files(folder):
    """The files of a Studio package. A mistyped folder must never look like a clean one."""
    found = files(folder) if Path(folder).is_dir() else {}
    require(PROGRAM in found, f"There is no {PROGRAM} in {folder}. Choose the package folder.")
    return found


# --- compare --------------------------------------------------------------


def why_different(a, b):
    """Name the cause where the file itself shows it. Say so when it does not."""
    if a[:2] != b"MZ" or b[:2] != b"MZ":
        return ["Different contents"]
    one, two = Pe(a), Pe(b)
    found = []
    if one.time != two.time:
        found.append("Build time or content number in the program header")
    if one.debug_file() != two.debug_file():
        found.append("Path of the debug file")
    if len(a) != len(b):
        found.append(f"Size differs by {abs(len(a) - len(b))} bytes")
    else:
        found.append(f"{sum(x != y for x, y in zip(a, b))} bytes differ")
    return found


def compare(a, b):
    left, right = files(a), files(b)
    require(left and right, "Both folders need files to compare.")
    changed = []
    for name in sorted(left.keys() & right.keys()):
        if left[name].stat().st_size != right[name].stat().st_size or sha(left[name]) != sha(right[name]):
            changed.append({"path": name, "why": why_different(left[name].read_bytes(), right[name].read_bytes())})
    only_a, only_b = sorted(left.keys() - right.keys()), sorted(right.keys() - left.keys())
    return {
        "same": len(left.keys() & right.keys()) - len(changed),
        "different": changed,
        "onlyInFirst": only_a,
        "onlyInSecond": only_b,
        "identical": not (changed or only_a or only_b),
    }


def check_files(folder, manifest):
    """Does the package hold exactly the files in the manifest?"""
    listed = made.read_manifest(manifest)
    want = {row["path"]: row["sha256"] for row in listed["files"]}
    have = {name: sha(path) for name, path in app_files(folder).items()}
    return {
        "missing": sorted(want.keys() - have.keys()),
        "added": sorted(have.keys() - want.keys()),
        "changed": sorted(name for name in want.keys() & have.keys() if want[name] != have[name]),
    }


# --- scan -----------------------------------------------------------------

# Windows two-byte text. Paths may hold any letter, so those runs start at the drive or the share.
WIDE = re.compile(rb"(?:[\x20-\x7e]\x00){6,}")
WIDE_PATH = re.compile(
    rb"(?:[A-Za-z]\x00:\x00|\\\x00)[\\/]\x00(?:[\x20-\xff]\x00|[\x00-\xff][\x01-\xd7\xf9-\xff]){1,200}"
)
# Letters in a folder name, with every letter outside basic Latin.
LETTER = rb"\w .+\x80-\xff-"
NUMBER = rb"(?:25[0-5]|2[0-4]\d|1?\d?\d)"
PATTERNS = {
    "home folder": re.compile(
        rb"[A-Za-z]:[\\/]{1,2}Users[\\/]{1,2}[" + LETTER + rb"]{2,40}|/(?:home|Users)/[a-z][\w.-]{1,30}/", re.I
    ),
    # A name needs a letter or a number, or a pattern such as \w:/. would look like a path.
    "private folder": re.compile(
        rb"(?<![A-Za-z])[A-Za-z]:(?:[\\/]{1,2}[ .+-]?[\w\x80-\xff][" + LETTER + rb"]{0,59}){1,20}"
        rb"[\\/]{1,2}[.+-]?[\w\x80-\xff][\w.+\x80-\xff-]{0,79}"
    ),
    "network folder": re.compile(
        rb"(?<![\\\w])(?:\\\\){1,2}[A-Za-z0-9][\w.-]{1,40}(?:\\{1,2}[" + LETTER + rb"$]{1,60}){2,}"
    ),
    "email address": re.compile(rb"(?<![\w.+-])[\w.+-]{2,40}@[A-Za-z0-9-]{2,40}(?:\.[A-Za-z]{2,12}){1,2}(?![\w-])"),
    "private network address": re.compile(
        rb"(?<![\d.])(?:192\.168|10\."
        + NUMBER
        + rb"|172\.(?:1[6-9]|2\d|3[01]))\."
        + NUMBER
        + rb"\."
        + NUMBER
        + rb"(?![\d.])"
    ),
    # These keys may hold "-" anywhere. So may ordinary names such as sk-ecdsa-sha2-nistp256-cert-v01,
    # so a plain sk- text that has a "-" also needs a capital letter, which a random key always has.
    # A release build stores texts side by side, so a key can directly follow a letter or a digit. There,
    # a plain sk- text could be the end of a word such as task-, so it must look more like a random key.
    # sk-SK is Slovak in a list of languages stored as one text, such as hr-HRsk-SKsq-AL.
    "secret key": re.compile(
        rb"sk-(?:proj-|ant-\w{2,8}-)(?=[\w-]*[A-Z\d])[\w-]{24,}"
        rb"|(?<![\w-])sk-(?:(?=[\w-]*[A-Z])[\w-]{24,}|(?=\w*\d)\w{24,})"
        rb"|sk-(?!SK[a-z]{2,3}-)(?=[\w-]*[A-Z])(?=[\w-]*[a-z])(?=[\w-]*\d)[\w-]{32,}"
        rb"|gh[pousr]_[A-Za-z0-9]{30,}"
        rb"|github_pat_\w{30,}|AIza[\w-]{35}|xox[a-z]-[\w-]{10,}|AKIA[A-Z0-9]{16}"
        rb"|-----BEGIN [A-Z ]*PRIVATE KEY-----\s*[A-Za-z0-9+/=]{40}"
    ),
}
# Standard places on every Windows PC. They say nothing about the builder.
ORDINARY = re.compile(rb"[A-Za-z]:[\\/]{1,2}(?:Windows|Program ?Files|ProgramData)(?:[\\/]|$)", re.I)
# Reviewed by hand. The author's credit in encryption code, and the example in the light setup box.
PUBLIC_TEXT = {"appro@openssl.org", "192.168.1.24"}
COMMON_NAMES = {"user", "admin", "administrator", "runner", "public"}


def personal_words(extra=()):
    """This PC's own names, read when the check runs, so none are written in this file."""
    words, skipped = {}, []

    def add(kind, value):
        value = (value or "").strip()
        if len(value) >= 4 and value.lower() not in COMMON_NAMES:
            words[value] = kind
        elif value:
            skipped.append(kind)

    add("account name", os.environ.get("USERNAME") or os.environ.get("USER"))
    add("account name", Path.home().name)
    add("computer name", socket.gethostname())
    for key, kind in (("user.name", "person's name"), ("user.email", "person's email")):
        with suppress(BuildError, OSError):
            add(kind, capture(["git", "config", "--get", key]).decode("utf-8", "replace"))
    for value in extra:
        require(len(value.strip()) >= 4, "A word to look for needs at least 4 letters.")
        words[value.strip()] = "given word"
    return words, sorted(set(skipped))


PRIVATE = {"account name", "computer name", "person's name", "person's email", "given word"}


def look_for_words(data, words):
    """Each word in both kinds of text, whatever its case and however short the text around it is."""
    keys = {}
    for word, kind in words.items():
        for form in (word, word.replace(" ", ""), word.replace(" ", "-")):
            for text in (form, form.lower(), form.upper(), form.title()):
                for code in ("utf-8", "utf-16-le"):
                    # Lowering the bytes covers basic Latin. The four forms cover other letters.
                    keys[text.encode(code).lower()] = kind, code
    small, found = data.lower(), set()
    for key, (kind, code) in keys.items():
        at = small.find(key)
        if at >= 0:
            found.add((kind, data[at : at + len(key)].decode(code, "replace")))
    return found


def look(data, words):
    """(kind, text) pairs in plain text and in Windows two-byte text."""
    wide = [part[::2] for part in WIDE.findall(data)]
    wide += [part.decode("utf-16-le", "replace").encode() for part in WIDE_PATH.findall(data)]
    found = look_for_words(data, words)
    for block in (data, b"\n".join(wide)):
        for kind, pattern in PATTERNS.items():
            for match in pattern.finditer(block):
                if not ORDINARY.match(match[0]):
                    found.add((kind, match[0].decode("utf-8", "replace")))
    return found


def inner_files(path):
    """A file, and the files inside it when it is a ZIP. Python's own library is one."""
    data = path.read_bytes()
    yield "", data
    if data[:4] == b"PK\x03\x04":
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            for item in archive.infolist():
                if not item.is_dir():
                    yield "!" + item.filename, archive.read(item)


def public_credits(source, words):
    """The exact places where a person's name is public: the app's ID and lines in the committed notices."""
    source, found, company = Path(source), [], []
    config = source / "crates/studio-app/tauri.conf.json"
    if config.is_file():
        app = json.loads(made.text_of(config))["identifier"]
        found.append(app)
        # Tauri writes the middle part of the ID as the company in the program's file details.
        company = [f"CompanyName\0\0{app.split('.')[1]}\0".encode("utf-16-le")]
    for name in ("THIRD_PARTY_NOTICES.md", "LICENSE"):
        found += made.text_of(source / name).splitlines() if (source / name).is_file() else []
    names = {word: kind for word, kind in words.items() if kind == "person's name"}
    return company + [text.strip().encode() for text in found if look_for_words(text.encode(), names)]


def scan(folder, source, extra=()):
    """This PC's names must not be anywhere. Other private text must not be in our files, or in a
    file nobody knows. In known files from other projects it is only listed."""
    folder, package = Path(folder), app_files(folder)
    words, skipped = personal_words(extra)
    credits = public_credits(source, words)
    rows = [(name, path, component_of(name) in ("studio", None)) for name, path in package.items()]
    # These are compressed inside the program, so a search of the program cannot see them.
    interface = files(Path(source) / "studio-ui")
    require(interface, "Choose the source folder made by the export step.")
    rows += [(f"studio-ui/{name}", path, name not in made.EMBEDDED) for name, path in interface.items()]
    report = {"private": [], "credits": [], "others": []}
    for name, path, ours in rows:
        for inside, data in inner_files(path):
            place = name + inside
            finds = [(kind, text, "file name") for kind, text in look_for_words(place.encode(), words)]
            for text in credits:
                if text in data:
                    report["credits"].append(
                        {"file": place, "in": "contents", "kind": "credit", "text": text.replace(b"\0", b"").decode()}
                    )
                    data = data.replace(text, b" ")
            finds += [(kind, text, "contents") for kind, text in look(data, words)]
            for kind, text, where in sorted(finds):
                group = "credits" if text in PUBLIC_TEXT else "private" if ours or kind in PRIVATE else "others"
                report[group].append({"file": place, "in": where, "kind": kind, "text": text[:160]})
    report |= {"packageFiles": len(package), "interfaceFiles": len(interface), "notSearched": skipped}
    return report


# --- libraries ------------------------------------------------------------

# Part of Windows 10 version 1703 and later, though its files name another maker.
ICU = {"icu.dll", "icuuc.dll", "icuin.dll"}
# Installed by the Visual C++ package, not by Windows.
RUNTIME = re.compile(r"(vcruntime|msvcp|msvcr|concrt|vcomp|vccorlib|mfc)\d+", re.I)
VIRTUAL = re.compile(r"(api|ext)-ms-", re.I)


def windows_library(name):
    if RUNTIME.match(name):
        return False
    if VIRTUAL.match(name) or name.lower() in ICU:
        return True
    path = Path(os.environ["SYSTEMROOT"]) / "System32" / name
    # Drivers and other programs also install into System32.
    return path.is_file() and "microsoft" in Pe(path.read_bytes()).company().lower()


def libraries(folder, system=windows_library):
    """Libraries that a program needs and that a new Windows PC may not have."""
    programs = {n: p for n, p in app_files(folder).items() if p.suffix.lower() in (".exe", ".dll", ".pyd")}
    beside = {}
    for name in programs:
        parent, _, file = name.rpartition("/")
        beside.setdefault(parent, set()).add(file.lower())
    shared = beside.get("obs-runtime/bin/64bit", set())
    known, missing = {}, {}
    for name, path in programs.items():
        # Studio puts the OBS folder on the search path before it starts obs-ffmpeg-mux.
        uses_obs = name.startswith("obs-runtime/") or name == "obs-ffmpeg-mux.exe"
        near = beside[name.rpartition("/")[0]] | (shared if uses_obs else set())
        pe = Pe(path.read_bytes())
        for when, wanted in (("start", pe.imports()), ("later", pe.later_imports())):
            for library in wanted:
                key = library.lower()
                if key in near:
                    continue
                if key not in known:
                    known[key] = system(library)
                if not known[key]:
                    missing.setdefault(library, {"start": [], "later": []})[when].append(name)
    return {"programs": len(programs), "missing": dict(sorted(missing.items(), key=lambda i: i[0].lower()))}


# --- run ------------------------------------------------------------------

NEEDED = (
    "SystemRoot",
    "SystemDrive",
    "WINDIR",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramData",
    "ComSpec",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
    # Studio locks its private files to the account that is signed in, so these stay real.
    "USERNAME",
    "USERDOMAIN",
    "COMPUTERNAME",
)


def bare_environment(home):
    """What a new account on a PC without development tools would have."""
    home = Path(home)
    env = {key: os.environ[key] for key in NEEDED if key in os.environ}
    windows = env["SystemRoot"]
    places = {
        "USERPROFILE": home / "User",
        "LOCALAPPDATA": home / "User/AppData/Local",
        "APPDATA": home / "User/AppData/Roaming",
        "TEMP": home / "Temp",
        "TMP": home / "Temp",
        "LOGICCUT_ARTIFACT_DIR": home / "Library",
        "LOGICCUT_AUTH_HOME": home / "Account",
        "WEBVIEW2_USER_DATA_FOLDER": home / "Web view",
    }
    for path in places.values():
        path.mkdir(parents=True, exist_ok=True)
    env.update({key: str(path) for key, path in places.items()})
    env.update(
        PATH=os.pathsep.join([rf"{windows}\System32", windows, rf"{windows}\System32\Wbem"]),
        PATHEXT=".COM;.EXE;.BAT;.CMD",
        LOGICCUT_MOCK_OBS="1",
        HTTP_PROXY="http://127.0.0.1:9",
        HTTPS_PROXY="http://127.0.0.1:9",
        NO_PROXY="127.0.0.1,localhost",
    )
    return env


class Port(ctypes.Structure):
    _fields_ = [("key", ctypes.c_void_p), ("port", wintypes.HANDLE)]


class Limits(ctypes.Structure):
    """JOBOBJECT_EXTENDED_LIMIT_INFORMATION. Only the flags are set."""

    _fields_ = [("times", ctypes.c_int64 * 2), ("flags", wintypes.DWORD), ("rest", ctypes.c_size_t * 15)]


def kernel():
    api = ctypes.WinDLL("kernel32", use_last_error=True)
    handle, number, pointer = wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER
    api.OpenProcess.restype = api.CreateJobObjectW.restype = api.CreateIoCompletionPort.restype = handle
    api.OpenProcess.argtypes = [number, wintypes.BOOL, number]
    api.CloseHandle.argtypes = [handle]
    api.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
    api.CreateIoCompletionPort.argtypes = [handle, handle, ctypes.c_size_t, number]
    api.SetInformationJobObject.argtypes = [handle, ctypes.c_int, ctypes.c_void_p, number]
    api.QueryInformationJobObject.argtypes = [handle, ctypes.c_int, ctypes.c_void_p, number, ctypes.c_void_p]
    api.AssignProcessToJobObject.argtypes = [handle, handle]
    api.GetQueuedCompletionStatus.argtypes = [
        handle,
        pointer(number),
        pointer(ctypes.c_size_t),
        pointer(ctypes.c_size_t),
        number,
    ]
    api.QueryFullProcessImageNameW.argtypes = [handle, number, wintypes.LPWSTR, pointer(number)]
    api.K32EnumProcessModulesEx.argtypes = [handle, ctypes.c_void_p, number, pointer(number), number]
    api.K32GetModuleFileNameExW.argtypes = [handle, wintypes.HMODULE, wintypes.LPWSTR, number]
    return api


def program_path(pid):
    api = kernel()
    handle = api.OpenProcess(0x1000, False, pid)
    if not handle:
        return ""
    try:
        text, size = ctypes.create_unicode_buffer(32768), wintypes.DWORD(32768)
        return text.value if api.QueryFullProcessImageNameW(handle, 0, text, ctypes.byref(size)) else ""
    finally:
        api.CloseHandle(handle)


def modules(pid):
    """Libraries that a running program has loaded."""
    api = kernel()
    handle = api.OpenProcess(0x0410, False, pid)
    if not handle:
        return set()
    try:
        room = (wintypes.HMODULE * 2048)()
        used = wintypes.DWORD()
        if not api.K32EnumProcessModulesEx(handle, room, ctypes.sizeof(room), ctypes.byref(used), 3):
            return set()
        found = set()
        for item in room[: used.value // ctypes.sizeof(wintypes.HMODULE)]:
            text = ctypes.create_unicode_buffer(32768)
            if api.K32GetModuleFileNameExW(handle, item, text, 32768):
                found.add(text.value)
        return found
    finally:
        api.CloseHandle(handle)


class Watch:
    """Starts programs in a Windows job, which reports every program they start in turn.

    Libraries are only sampled, about ten times a second. Files that are read are not seen."""

    def __init__(self):
        self.api = kernel()
        self.programs, self.libraries, self.started, self.unnamed = set(), set(), 0, 0
        self.job = self.api.CreateJobObjectW(None, None)
        self.port = self.api.CreateIoCompletionPort(wintypes.HANDLE(-1), None, 0, 1)
        port, limits = Port(None, self.port), Limits(flags=0x2000)  # Closing the job ends what is left.
        for kind, value in ((7, port), (9, limits)):
            done = self.api.SetInformationJobObject(self.job, kind, ctypes.byref(value), ctypes.sizeof(value))
            require(done, "Windows did not allow the check to follow the programs.")
        self.done = threading.Event()
        self.threads = [threading.Thread(target=t, daemon=True) for t in (self.name_programs, self.note_libraries)]
        for thread in self.threads:
            thread.start()

    def start(self, command, **options):
        """The program waits until it is in the job, so nothing it starts can be missed."""
        child = subprocess.Popen(command, creationflags=NO_WINDOW | 4, **options)
        handle = wintypes.HANDLE(int(child._handle))
        if not self.api.AssignProcessToJobObject(self.job, handle) or ctypes.WinDLL("ntdll").NtResumeProcess(handle):
            child.kill()
            raise BuildError("Windows did not allow the check to follow the program.")
        return child

    def name_programs(self):
        kind, key, pid = wintypes.DWORD(), ctypes.c_size_t(), ctypes.c_size_t()
        parts = [ctypes.byref(part) for part in (kind, key, pid)]
        while True:
            if not self.api.GetQueuedCompletionStatus(self.port, *parts, 100):
                if self.done.is_set():
                    return
            elif kind.value == 6:  # A new process in the job.
                self.started += 1
                path = program_path(pid.value)
                if path:
                    self.programs.add(path)
                else:
                    self.unnamed += 1

    def note_libraries(self):
        while not self.done.wait(0.1):
            for pid, path in self.left().items():
                if "edgewebview" not in path.lower():
                    self.libraries |= modules(pid)

    def left(self):
        """Programs from this run that are still alive."""
        room = (ctypes.c_size_t * 1025)()
        self.api.QueryInformationJobObject(self.job, 3, room, ctypes.sizeof(room), None)
        count = ctypes.cast(room, ctypes.POINTER(wintypes.DWORD))[1]
        return {pid: program_path(pid) or "a program without a name" for pid in room[1 : count + 1]}

    def close(self, wait=15):
        """Give the programs a moment to end, note what is left, then end that too."""
        until = time.monotonic() + wait
        while self.left() and time.monotonic() < until:
            time.sleep(0.25)
        still = sorted(set(self.left().values()))
        self.done.set()
        for thread in self.threads:
            thread.join(10)
        for handle in (self.job, self.port):
            self.api.CloseHandle(handle)
        return still

    def outside(self, app):
        """Anything used that is not in the package, in Windows or in the web view."""
        allowed = [Path(app), Path(os.environ["SYSTEMROOT"])]
        for key in ("ProgramFiles(x86)", "ProgramFiles"):
            if key in os.environ:
                allowed.append(Path(os.environ[key]) / "Microsoft/EdgeWebView")
        allowed = tuple(str(p).lower() + "\\" for p in allowed)
        paths = {p.removeprefix("\\\\?\\") for p in self.programs | self.libraries}
        return sorted(p for p in paths if not p.lower().startswith(allowed))


def put_back(away, folder):
    """Windows can hold a folder for a moment after a program closes."""
    for pause in (0.5, 1, 2, 0):
        try:
            away.rename(folder)
            return True
        except OSError:
            time.sleep(pause)
    return False


@contextmanager
def hidden(folders):
    """Rename build folders for the length of the run, so a hidden need for them shows."""
    pairs = [(folder.with_name(folder.name + " hidden by verify_build"), folder) for folder in map(Path, folders)]
    for away, folder in pairs:
        require(not away.exists(), f"An earlier run left {folder} hidden. Rename {away} back first.")
        require(folder.is_dir(), f"There is no folder {folder} to hide.")
    moved = []
    try:
        for away, folder in pairs:
            folder.rename(away)
            moved.append((away, folder))
        yield
    finally:
        stuck = [pair for pair in reversed(moved) if not put_back(*pair)]
        if stuck:
            names = "; ".join(f"{folder} is now {away}" for away, folder in stuck)
            raise BuildError(f"These folders could not be renamed back. Nothing in them was changed. {names}")


def wait_for(test, seconds, message):
    until = time.monotonic() + seconds
    while not (value := test()):
        require(time.monotonic() < until, message)
        time.sleep(0.1)
    return value


@contextmanager
def studio(watch, app, home, *options, extra=None):
    """Start the packaged program. Refuse unless every folder it can write to is scratch."""
    env = bare_environment(home)
    for key in ("USERPROFILE", "LOCALAPPDATA", "APPDATA", "TEMP", "LOGICCUT_ARTIFACT_DIR", "LOGICCUT_AUTH_HOME"):
        require(Path(env[key]).is_relative_to(home), "The scratch library is not set. Studio was not started.")
    env.update(extra or {})
    # Only --verify-ui makes a packaged program use the scratch library.
    command = [str(app / PROGRAM), "--verify-ui", *options]
    with (home / "studio.log").open("ab") as log:
        child = watch.start(command, cwd=home, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        try:
            yield child
        except BaseException:
            child.kill()
            raise
        finally:
            try:
                child.wait(timeout=45)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=10)


def read_when_ready(path):
    """Studio may be putting the file in place right now. Then there is nothing to read yet."""
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def ffmpeg(app, *args):
    command = [app / "bin/ffmpeg.exe", "-v", "error", "-nostdin", "-threads", "2", *args]
    return capture([str(part) for part in command], timeout=240)


def picture(app, path, at):
    """The average color of the middle of one frame, decoded by the packaged FFmpeg."""
    look_at = "crop=iw/4:ih/4,scale=1:1:flags=area,format=rgb24"
    raw = ffmpeg(app, "-ss", at, "-i", path, "-frames:v", "1", "-vf", look_at, "-f", "rawvideo", "-")
    require(len(raw) == 3, f"{Path(path).name} has no picture at {at} seconds.")
    return list(raw)


def probe(app, path):
    options = ["-v", "error", "-show_streams", "-show_format", "-of", "json", str(path)]
    return json.loads(capture([str(app / "bin/ffprobe.exe"), *options], timeout=120))


def near(a, b, limit=12):
    return all(abs(x - y) <= limit for x, y in zip(a, b))


def make_clip(app, path):
    """One second of red, then two of blue, with a tone."""
    inputs = ("color=c=#c02040:s=640x360:r=30:d=1", "color=c=#2060c0:s=640x360:r=30:d=2", "sine=f=440:d=3:r=48000")
    args = [part for text in inputs for part in ("-f", "lavfi", "-i", text)]
    args += ["-filter_complex", "[0][1]concat=n=2:v=1[v]", "-map", "[v]", "-map", "2:a"]
    ffmpeg(app, *args, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", path)


def check_service(watch, app, home):
    """Scenes and a simulated recording, then a real cut and a real export of a file."""
    receipt = home / "Library/phase6-server.json"
    clip = home / "My clip one.mp4"
    make_clip(app, clip)
    before = sha(clip)
    with studio(watch, app, home, "--serve-ui") as child:

        def started():
            require(child.poll() is None, "Studio closed while starting.")
            return read_when_ready(receipt)

        found = wait_for(started, 120, "Studio did not start.")
        require(found["pid"] == child.pid, "Another program answered.")
        address = urllib.parse.urlsplit(found["url"])
        token = urllib.parse.parse_qs(address.fragment)["token"][0]

        def ask(op, **args):
            request = urllib.request.Request(
                f"http://{address.netloc}/api",
                data=json.dumps({"op": op, "args": args}).encode(),
                headers={"Content-Type": "application/json", "X-Studio-Token": token},
            )
            answer = json.load(HTTP.open(request, timeout=150))
            require(answer["ok"], f"{op} failed. {answer.get('error')}")
            return answer["result"]

        def tool(tool_name, **args):
            return ask("tool", tool=tool_name, arguments=args)

        tool("obs_create_scene", name="Second look")
        require("Second look" in json.dumps(tool("obs_list_scenes")), "The new scene is missing.")
        tool("obs_start_recording")
        tool("obs_stop_recording")
        cut = {"file": str(clip), "preset": "clip", "selection": {"start": 1.2, "end": 2.2}}
        job = ask("logiccut_run", preset="export", config=cut)["id"]

        def finished():
            state = ask("logiccut_jobs")[job]
            return state if state["status"] in ("done", "error") else None

        state = wait_for(finished, 300, "The export did not finish.")
        ask("shutdown")
    require(state["status"] == "done", f"The export failed. {state.get('result')}")
    output = Path(state["result"]["output"])
    require(output.is_relative_to(home), "The export went outside the scratch library.")
    details = probe(app, output)
    video = next(s for s in details["streams"] if s["codec_type"] == "video")
    seconds = float(details["format"]["duration"])
    require((video["width"], video["height"]) == (1280, 720), "The export has the wrong size.")
    require(abs(seconds - 1) < 0.12, f"The export lasts {seconds:.2f} seconds, not 1.")
    # The first second of the clip is red. Blue proves that the cut is where it was asked for.
    color = picture(app, output, 0.1)
    require(near(color, (0x20, 0x60, 0xC0)), f"The export shows the wrong part of the clip. {color}")
    require(sha(clip) == before, "The original clip changed.")
    require(child.returncode == 0, "Studio did not close cleanly.")
    return {
        "scenes": "made and listed",
        "recording": "simulated, started and stopped",
        "export": {"size": [1280, 720], "seconds": round(seconds, 3), "color": color},
    }


def solid(name, at, count, color):
    return {"id": name, "kind": "solid", "track": "v", "at": at, "n": count, "color": color}


MOVIE = {
    "format": "logiccut.movie/1",
    "title": "Clean run",
    "rate": "30",
    "width": 640,
    "height": 360,
    "background": "#000000",
    "tracks": [{"id": "v", "role": "picture"}, {"id": "t", "role": "title"}],
    "assets": [],
    "clips": [
        solid("a", 0, 15, "#208050"),
        solid("b", 15, 30, "#a06020"),
        {"id": "c", "kind": "title", "track": "t", "at": 0, "n": 45, "text": "Hello", "size": 40}
        | {"x": 0, "y": 10, "w": 640, "h": 60},
    ],
}


def studio_page(engine, address):
    browser = engine.chromium.connect_over_cdp(address)
    until = time.monotonic() + 90
    while time.monotonic() < until:
        for context in browser.contexts:
            for page in context.pages:
                if "tauri.localhost" in page.url:
                    return page
        # A Playwright wait is what delivers a page that opens after connecting.
        early = next((p for c in browser.contexts for p in c.pages), None)
        if early:
            early.wait_for_timeout(250)
        else:
            browser.contexts[0].wait_for_event("page", timeout=60000)
    raise BuildError("The Studio page did not open.")


def check_window(watch, app, home):
    """The real desktop window, kept hidden, renders a small movie with a title."""
    try:
        from playwright.sync_api import sync_playwright
    except ImportError:
        raise BuildError("The window check needs Playwright for Python. Leave out --window to skip it.") from None
    with socket.socket() as spare:
        spare.bind(("127.0.0.1", 0))
        port = spare.getsockname()[1]
    options = f"--remote-debugging-port={port} --disable-background-networking --mute-audio --no-first-run"
    errors = []
    with studio(watch, app, home, extra={"WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": options}) as child:

        def ready():
            require(child.poll() is None, "Studio closed while starting.")
            try:
                return json.load(HTTP.open(f"http://127.0.0.1:{port}/json/version", timeout=1))
            except OSError:
                return None

        info = wait_for(ready, 150, "The Studio window did not open.")
        with sync_playwright() as engine:
            page = studio_page(engine, info["webSocketDebuggerUrl"])
            page.on("pageerror", lambda error: errors.append(str(error)))
            page.wait_for_load_state("load")
            page.wait_for_timeout(3000)
            call = "([action,args])=>window.__TAURI__.core.invoke('studio_movie',{action,args})"
            args = {"movie": MOVIE, "entries": [], "profile": "web", "options": {}}
            job = page.evaluate(call, ["render", args])["id"]
            until = time.monotonic() + 300
            while (state := page.evaluate(call, ["watch", {"id": job}]))["status"] in ("queued", "running"):
                require(time.monotonic() < until, "The movie did not finish.")
                page.wait_for_timeout(250)
            page.screenshot(path=home / "Studio window.png")
            page.evaluate("document.querySelector('#windowClose').click()")
    require(state["status"] == "done", f"The movie failed. {state.get('error')}")
    output = Path(state["result"]["path"])
    require(output.is_relative_to(home), "The movie went outside the scratch library.")
    colors = [picture(app, output, 0.2), picture(app, output, 1.1)]
    good = near(colors[0], (0x20, 0x80, 0x50)) and near(colors[1], (0xA0, 0x60, 0x20))
    require(good, f"The movie shows the wrong pictures. {colors}")
    band = "crop=640:70:0:0,format=gray"
    title = ffmpeg(app, "-i", output, "-frames:v", "1", "-vf", band, "-f", "rawvideo", "-")
    require(max(title) - min(title) > 80, "The movie has no visible title.")
    require(not errors, f"The page reported an error. {errors[:2]}")
    require(child.returncode == 0, f"The window did not close cleanly. {child.returncode}")
    return {"movie": {"seconds": float(probe(app, output)["format"]["duration"]), "colors": colors}}


def check_connector(watch, app, home):
    """The connector for outside assistants answers with simulated capture."""
    client = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "check", "version": "1"}}
    asks = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": client},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]
    pipes = dict.fromkeys(("stdin", "stdout", "stderr"), subprocess.PIPE)
    child = watch.start([str(app / "logiccut-mcp.exe")], cwd=home, env=bare_environment(home), **pipes)
    try:
        out, problem = child.communicate("".join(json.dumps(ask) + "\n" for ask in asks).encode(), timeout=60)
    finally:
        child.kill()
    answers = [json.loads(line) for line in out.splitlines() if line.strip()]
    tools = next((a["result"]["tools"] for a in answers if a.get("id") == 2), [])
    require(tools, f"The connector gave no tools. {problem[-300:].decode('utf-8', 'replace')}")
    return {"tools": len(tools)}


def run(folder, scratch, hide=(), window=False):
    require(os.name == "nt", "This check needs Windows.")
    original = app_files(folder)
    scratch = made.new_folder(scratch)
    report = {
        "passed": False,
        "capture": "simulated. No camera or microphone was used. OBS was only asked its version.",
    }
    try:
        with hidden(hide):
            run_checks(original, scratch, window, report)
    except Exception as error:  # Every failure must reach the report, whatever part it came from.
        report["passed"] = False
        report["failed"] = " ".join(messages(error))
    write_new(scratch / "run.json", json.dumps(report, indent=2) + "\n")
    return report


def messages(error):
    """This error and the ones it followed, first one first."""
    found = []
    while error:
        known = isinstance(error, BuildError)
        found.insert(0, str(error) if known else f"The check stopped. {type(error).__name__}: {error}")
        error = None if error.__suppress_context__ else error.__context__
    return found


def run_checks(original, scratch, window, report):
    app = scratch / "Studio folder with spaces" / "LogicCut Studio"
    print("Copying", len(original), "files", flush=True)
    for name, path in original.items():
        (app / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, app / name)
    before = {name: sha(path) for name, path in files(app).items()}
    report["files"] = len(before)
    checks = {"service": check_service, "window": check_window, "connector": check_connector}
    if not window:
        del checks["window"]
    watch = Watch()
    try:
        for name, check in checks.items():
            print("Checking", name, flush=True)
            report[name] = check(watch, app, made.new_folder(scratch / f"Home for {name}"))
    finally:
        report["leftRunning"] = watch.close()
        report["outsideProgramsAndLibraries"] = watch.outside(app)
        report["programs"] = sorted({Path(p).name.lower() for p in watch.programs})
        report["programsStarted"] = watch.started
        report["programsTooShortToName"] = watch.unnamed
        report["filesRead"] = "not followed. Only a clean PC can show that no outside file is needed."
    # Studio opens obs.dll for a moment to read its version. Real capture would also load these.
    capture_parts = ("obs-runtime\\core\\", "obs-runtime\\obs-plugins\\", "libobs-d3d11.dll", "libobs-opengl.dll")
    report["realCaptureStarted"] = any(part in path.lower() for path in watch.libraries for part in capture_parts)
    report["packageUnchanged"] = {name: sha(path) for name, path in files(app).items()} == before
    unwanted = ("outsideProgramsAndLibraries", "leftRunning", "realCaptureStarted", "programsTooShortToName")
    report["passed"] = report["packageUnchanged"] and not any(report[key] for key in unwanted)


# --- tests ----------------------------------------------------------------


def fake_pe(imports=(), debug="", stamp=7):
    """A small but well-formed 64-bit Windows library made from nothing."""
    body, base = bytearray(4096), 0x1000
    spot = 1024

    def put(data):
        nonlocal spot
        at = spot
        body[at : at + len(data)] = data
        spot += len(data) + 1
        return base + at

    for i, name in enumerate(imports):
        struct.pack_into("<I", body, 20 * i + 12, put(name.encode()))
    link = b"RSDS" + bytes(20) + debug.encode() + b"\0"
    raw = put(link)
    struct.pack_into("<IIII", body, 900 + 12, 2, len(link), raw, raw - base + 1024)
    head = bytearray(1024)
    head[:2] = b"MZ"
    struct.pack_into("<I", head, 0x3C, 64)
    struct.pack_into("<4sHHIIIHH", head, 64, b"PE\0\0", 0x8664, 1, stamp, 0, 0, 240, 0)
    struct.pack_into("<HBB", head, 88, 0x20B, 14, 44)
    struct.pack_into("<I", head, 88 + 108, 16)
    struct.pack_into("<II", head, 88 + 112 + 8, base, 20 * (len(imports) + 1))
    struct.pack_into("<II", head, 88 + 112 + 48, base + 900, 28)
    struct.pack_into("<IIII", head, 88 + 240 + 8, 4096, base, 4096, 1024)
    return bytes(head + body)


class Checks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="verify build ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()

    @staticmethod
    def put(base, path, data):
        file = base / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(data if isinstance(data, bytes) else data.encode())
        return file

    def folder(self, name, **content):
        base = self.root / name
        base.mkdir()
        for path, data in content.items():
            self.put(base, path, data)
        return base

    def test_same_folders_are_identical(self):
        a, b = (self.folder(n, one="1", two="2") for n in "ab")
        self.assertTrue(compare(a, b)["identical"])

    def test_every_kind_of_difference_is_found(self):
        a = self.folder("a", same="s", changed="1", gone="x")
        b = self.folder("b", same="s", changed="2", extra="y")
        result = compare(a, b)
        self.assertFalse(result["identical"])
        self.assertEqual([r["path"] for r in result["different"]], ["changed"])
        self.assertEqual((result["onlyInFirst"], result["onlyInSecond"], result["same"]), (["gone"], ["extra"], 1))

    def test_a_program_difference_is_explained(self):
        why = why_different(fake_pe(stamp=1, debug=r"D:\one\x.pdb"), fake_pe(stamp=2, debug=r"D:\two\x.pdb"))
        self.assertIn("Build time or content number in the program header", why)
        self.assertIn("Path of the debug file", why)

    def test_empty_folders_are_not_called_identical(self):
        with self.assertRaises(BuildError):
            compare(self.folder("a"), self.folder("b"))

    def app(self, name="app", **content):
        return self.folder(name, **{PROGRAM: fake_pe(), **content})

    def listed(self, base):
        rows = [{"path": n, "sha256": sha(p)} for n, p in files(base).items()]
        value = {"format": made.FORMAT, "files": rows, "problems": [{"kind": "x", "count": 1, "items": ["y"]}]}
        return self.put(self.root, "manifest.json", json.dumps(value | {"seal": made.seal(value)}))

    def test_changed_added_and_missing_files_are_found(self):
        base = self.app(a="1", b="2", c="3")
        listed = self.listed(base)
        self.assertEqual(check_files(base, listed), {"missing": [], "added": [], "changed": []})
        self.put(base, "a", "9")
        (base / "b").unlink()
        self.put(base, "new.dll", "4")
        self.assertEqual(check_files(base, listed), {"missing": ["b"], "added": ["new.dll"], "changed": ["a"]})

    def test_an_edited_manifest_is_refused(self):
        listed = self.listed(self.app(a="1"))
        original = json.loads(listed.read_text())
        for key, value in (("files", []), ("problems", []), ("commit", "0" * 40)):
            listed.write_text(json.dumps(original | {key: value}))
            with self.assertRaisesRegex(BuildError, "edited"):
                check_files(self.root / "app", listed)

    def test_a_missing_folder_is_never_a_pass(self):
        source = self.folder("source", **{"studio-ui/a.js": "x"})
        for folder in (self.root / "nope", self.folder("empty")):
            for check in (lambda f: scan(f, source), libraries, lambda f: run(f, self.root / "scratch")):
                with self.assertRaisesRegex(BuildError, PROGRAM):
                    check(folder)
        with self.assertRaisesRegex(BuildError, "source"):
            scan(self.app(), self.root / "nope")

    def test_paths_are_found_in_both_kinds_of_text(self):
        path = "Q:\\Users\\morgan.example\\code\\main.rs"
        for data in (path.encode(), b"\1\2" + path.encode("utf-16-le") + b"\0\0"):
            self.assertIn("home folder", {kind for kind, _ in look(b"\0" * 40 + data, {})})

    def test_odd_alignment_does_not_hide_a_path(self):
        data = b"\0\0\0" + "R:\\work\\deep\\folder\\file.c".encode("utf-16-le")
        self.assertIn("private folder", {kind for kind, _ in look(data, {})})

    def test_names_emails_addresses_and_keys(self):
        text = b"by Quill Tester qt@example.org at 192.168.4.20 key sk-" + b"a1" * 16
        kinds = {kind for kind, _ in look(text, {"quill tester": "person's name"})}
        self.assertEqual(kinds, {"person's name", "email address", "private network address", "secret key"})

    def test_random_keys_with_dashes_are_found_whole(self):
        letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-"
        pick = random.Random(20261223)
        for start in ("sk-ant-api03-", "sk-proj-", "sk-"):
            missed = []
            for _ in range(2000):
                key = start + "".join(pick.choices(letters, k=pick.randint(40, 120)))
                for data in (f'key = "{key}"'.encode(), b"\1\0\2" + key.encode("utf-16-le") + b"\0\0"):
                    if ("secret key", key) not in look(data, {}):
                        missed.append(key)
            self.assertEqual(len(missed), 0, f"{start} keys missed, such as {missed[:1]}")

    @staticmethod
    def made_up_keys(start, count, pick):
        """Random keys. Nearly every real one has a capital, a small letter and a digit, so each of these has."""
        letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-"
        keys = []
        while len(keys) < count:
            key = "".join(pick.choices(letters, k=pick.randint(32, 100)))
            if re.search("[A-Z]", key) and re.search("[a-z]", key) and re.search(r"\d", key):
                keys.append(start + key)
        return keys

    def test_keys_joined_to_the_text_before_them_are_found(self):
        pick = random.Random(20261224)
        for start in ("sk-ant-api03-", "sk-proj-", "sk-"):
            for key in self.made_up_keys(start, 500, pick):
                for before in ("content-type", "HTTP2", "SERVICE_KEY_", "x-api-", "ta"):
                    text = before + key
                    for data in (text.encode(), b"\1\0\2" + text.encode("utf-16-le") + b"\0\0"):
                        self.assertIn(("secret key", key), look(data, {}), before)

    @unittest.skipUnless(shutil.which("cargo"), "Needs Rust")
    def test_keys_in_a_release_built_program_are_found(self):
        pick = random.Random(20261225)
        keys = [k for s in ("sk-ant-api03-", "sk-proj-", "sk-") for k in self.made_up_keys(s, 12, pick)]
        studio = (Path(__file__).resolve().parent.parent / "Cargo.toml").read_text("utf-8")
        release = re.search(r"^\[profile\.release\]\n(?:[^\[\n].*\n)+", studio, re.M)[0]
        self.assertIn('lto = "fat"', release)
        calls = "".join(
            f'#[inline(never)] fn call{i}(m: &mut Vec<String>) {{ m.push("content-type".into()); m.push('
            f'std::env::var("SERVICE_KEY_{i}").unwrap_or_else(|_| "{key}".into())); }}\n'
            for i, key in enumerate(keys)
        )
        uses = " ".join(f"call{i}(&mut m);" for i in range(len(keys)))
        base = self.folder("small program")
        self.put(base, "src/main.rs", calls + f'fn main() {{ let mut m = vec![]; {uses} println!("{{m:?}}"); }}\n')
        name = '[package]\nname = "small"\nversion = "0.0.0"\nedition = "2021"\n\n[workspace]\n\n'
        self.put(base, "Cargo.toml", name + release)
        command = ["cargo", "build", "--release", "--offline", "--quiet", "--target-dir", str(base / "target")]
        built = subprocess.run(command, cwd=base, capture_output=True, text=True, creationflags=NO_WINDOW)
        self.assertEqual(built.returncode, 0, built.stderr)
        program = next((base / "target/release").glob("small*.exe")).read_bytes()
        places = [program.find(key.encode()) for key in keys]
        self.assertNotIn(-1, places)
        # Without a key right after a letter or a digit, this test would prove nothing.
        self.assertTrue(any(program[at - 1 : at].isalnum() for at in places))
        found = [text for kind, text in look(program, {}) if kind == "secret key"]
        self.assertEqual([key for key in keys if not any(key in text for text in found)], [])

    def test_common_keys_and_short_or_shared_or_foreign_paths(self):
        cases = {
            "secret key": ["github_pat_" + "1A_b" * 10, "AIza" + "Sy-_4" * 7, "xoxb-" + "12345-abc" * 2],
            "private folder": ["C:\\WindowsWork\\client\\main.rs", "D:\\private\\a.txt", "E:\\\\Größe\\\\a.txt"],
            "network folder": ["\\\\fileserver\\morgan\\movie.mov", "\\\\\\\\fileserver\\\\morgan\\\\movie.mov"],
            "home folder": ["C:\\Users\\Jörg\\Videos\\a.mov", "C:\\Users\\山田\\a.mov", "C:\\Users\\Зоя\\a.mov"],
        }
        for kind, texts in cases.items():
            for text in texts:
                for data in (text.encode(), b"\1\0\2" + text.encode("utf-16-le") + b"\0\0"):
                    if kind != "secret key" or data == text.encode():
                        self.assertIn(kind, {k for k, _ in look(data, {})}, (text, data[:3]))

    def test_names_in_any_letters_case_or_text_kind(self):
        for name in ("mia5", "Åsa Öberg", "Zoë Kim", "山田太郎", "Зоя Ким"):
            for text in (name, name.upper(), name.lower(), name.replace(" ", "")):
                for code in ("utf-8", "utf-16-le"):
                    data = b"\3\0\0" + text.encode(code) + b"\0\0"
                    self.assertTrue(look_for_words(data, {name: "account name"}), (text, code))
        self.assertFalse(look_for_words(b"nothing to see", {"mia5": "account name"}))

    def test_a_word_that_cannot_be_searched_is_said(self):
        with unittest.mock.patch.dict(os.environ, {"USERNAME": "bo"}):
            self.assertIn("account name", personal_words()[1])
        with self.assertRaisesRegex(BuildError, "4 letters"):
            personal_words(["abc"])

    def test_ordinary_text_is_quiet(self):
        text = rb"C:\Windows\System32\kernel32.dll C:\Program Files\App\bin\x.exe 10.0.26100.1 127.0.0.1 1.2.3.4"
        text += rb" [\w:/.\-] @media a@b task-force-2026-timing-window sk-ecdsa-sha2-nistp256-cert-v01"
        text += rb" sk-row-2-of-the-loading-list-view task-force-2026-timing-window-for-the-long-list"
        text += rb" disk-Usage2OfTheLoadingListView risk-ReportOfTheWholeLoadingListView"
        text += rb" ro-ROru-RUhr-HRsk-SKsq-ALsv-SEth-THtr-TRur-PKid-IDuk-UAbe-BYes-419zh-CN"
        self.assertEqual(look(text, {}), set())

    def test_a_leak_inside_a_zip_is_found_and_a_credit_is_not_a_leak(self):
        packed = io.BytesIO()
        with zipfile.ZipFile(packed, "w", zipfile.ZIP_DEFLATED) as archive:
            archive.writestr("lib/a.pyc", b"zz Q:\\Users\\somebody\\a.py")
        base = self.app(LICENSE="Work by Wren Maker")
        source = self.folder("source", **{"studio-ui/a.js": "x", "LICENSE": "Work by Wren Maker"})
        self.put(source, "crates/studio-app/tauri.conf.json", '{"identifier": "com.wrenmaker.app"}')
        self.put(base, "bin/python/python314.zip", packed.getvalue())
        company = "CompanyName\0\0wrenmaker\0".encode("utf-16-le")
        self.put(base, "logiccut-studio.exe", b"com.wrenmaker.app and codeword" + company)
        names = {"wren maker": "person's name", "codeword": "given word"}
        with unittest.mock.patch(f"{__name__}.personal_words", return_value=(names, [])):
            report = scan(base, source)
        self.assertEqual({r["file"] for r in report["others"]}, {"bin/python/python314.zip!lib/a.pyc"})
        self.assertEqual([r["kind"] for r in report["private"]], ["given word"])
        self.assertEqual({r["file"] for r in report["credits"]}, {"LICENSE", "logiccut-studio.exe"})
        # The same name anywhere else in those two files is a leak.
        self.put(base, "LICENSE", "Work by Wren Maker\nwren maker's laptop")
        self.put(base, "logiccut-studio.exe", b"com.wrenmaker.app and wrenmaker-pc" + company)
        with unittest.mock.patch(f"{__name__}.personal_words", return_value=(names, [])):
            report = scan(base, source)
        self.assertEqual(sorted(r["file"] for r in report["private"]), ["LICENSE", "logiccut-studio.exe"])

    def test_the_builders_name_fails_in_any_file_or_file_name(self):
        leak = b"C:\\Users\\quill77\\secret\\scene.json"
        base = self.app(**{"obs-runtime/core/x/x.json": leak, "obs-runtime/core/x/y.json": b"D:\\public\\build.c"})
        self.put(base, "stray-notes.txt", b"D:\\public\\build.c")
        self.put(base, "obs-runtime/data/Quill77-diary.txt", b"")
        source = self.folder("source", **{"studio-ui/a.js": "x"})
        with unittest.mock.patch(f"{__name__}.personal_words", return_value=({"quill77": "account name"}, [])):
            report = scan(base, source)
        self.assertEqual(
            {(r["file"], r["in"]) for r in report["private"]},
            {
                ("obs-runtime/core/x/x.json", "contents"),
                ("stray-notes.txt", "contents"),
                ("obs-runtime/data/Quill77-diary.txt", "file name"),
            },
        )
        self.assertEqual(
            {r["file"] for r in report["others"]}, {"obs-runtime/core/x/x.json", "obs-runtime/core/x/y.json"}
        )
        self.assertEqual((report["packageFiles"], report["interfaceFiles"]), (5, 1))

    def test_a_missing_library_is_found_and_python_does_not_lend_its_own(self):
        base = self.app()
        self.put(base, "logiccut-mcp.exe", fake_pe(["KERNEL32.dll", "VCRUNTIME140.dll"]))
        self.put(base, "bin/python/python.exe", fake_pe(["VCRUNTIME140.dll"]))
        self.put(base, "bin/python/vcruntime140.dll", fake_pe())
        self.put(base, "obs-runtime/core/x/x.dll", fake_pe(["obs.dll", "gone.dll"]))
        self.put(base, "obs-runtime/bin/64bit/obs.dll", fake_pe())
        missing = libraries(base, system=lambda name: name == "KERNEL32.dll")["missing"]
        self.assertEqual(missing["VCRUNTIME140.dll"]["start"], ["logiccut-mcp.exe"])
        self.assertEqual(missing["gone.dll"]["start"], ["obs-runtime/core/x/x.dll"])
        self.assertEqual(len(missing), 2)

    def test_the_visual_c_runtime_never_counts_as_windows(self):
        self.assertFalse(windows_library("VCRUNTIME140.dll"))
        self.assertFalse(windows_library("MSVCP140.dll"))
        self.assertTrue(windows_library("api-ms-win-crt-heap-l1-1-0.dll"))
        self.assertTrue(windows_library("KERNEL32.dll"))

    def test_the_run_environment_hides_tools_and_the_real_library(self):
        env = bare_environment(self.root / "Home")
        for name in ("cargo", "ffmpeg", "python", "node", "git"):
            self.assertIsNone(shutil.which(name, path=env["PATH"]), name)
        real, own = str(Path.home()).lower(), str(self.root).lower()
        for key, value in env.items():
            self.assertTrue(value.lower().startswith(own) or not value.lower().startswith(real), key)
        self.assertEqual(env["LOGICCUT_MOCK_OBS"], "1")

    def test_hidden_folders_come_back_after_a_failure(self):
        folder = self.folder("build", a="1")
        with self.assertRaises(RuntimeError), hidden([folder]):
            self.assertFalse(folder.exists())
            raise RuntimeError
        self.assertTrue((folder / "a").is_file())

    def test_every_folder_that_can_come_back_does(self):
        one, two = self.folder("one", a="1"), self.folder("two", a="1")
        with unittest.mock.patch.object(time, "sleep"):
            with self.assertRaisesRegex(BuildError, "could not be renamed back.*two is now"), hidden([one, two]):
                two.mkdir()
            self.assertTrue((one / "a").is_file())
            self.assertTrue((self.root / "two hidden by verify_build/a").is_file())
            with self.assertRaisesRegex(BuildError, "earlier run"), hidden([one, two]):
                self.fail("The run must not start.")
        self.assertTrue((one / "a").is_file())

    def test_a_receipt_that_is_not_ready_is_read_again(self):
        path = self.root / "receipt.json"
        self.assertIsNone(read_when_ready(path))
        path.write_text('{"pid": ')
        self.assertIsNone(read_when_ready(path))
        path.write_text('{"pid": 4}')
        with unittest.mock.patch.object(Path, "read_text", side_effect=PermissionError):
            self.assertIsNone(read_when_ready(path))
        self.assertEqual(read_when_ready(path), {"pid": 4})

    def test_a_failed_run_still_writes_its_report(self):
        with unittest.mock.patch(f"{__name__}.check_service", side_effect=PermissionError("held")):
            result = run(self.app(), self.root / "scratch")
        saved = json.loads((self.root / "scratch/run.json").read_text(encoding="utf-8"))
        self.assertEqual(saved, result)
        self.assertFalse(saved["passed"])
        self.assertIn("held", saved["failed"])

    def test_the_watch_sees_every_program_and_one_left_running(self):
        code = "import subprocess,sys,time;[subprocess.run(['hostname'],stdout=-3) for _ in range(5)];"
        code += "subprocess.Popen([sys.executable,'-c','import time;time.sleep(90)'],creationflags=0x08000000)"
        watch = Watch()
        child = watch.start([sys.executable, "-c", code])
        self.assertEqual(child.wait(60), 0)
        wait_for(lambda: watch.libraries, 30, "No library was seen.")
        alive = list(watch.left())
        still = watch.close(wait=0)
        self.assertGreaterEqual(watch.started, 7)
        self.assertTrue(any("python" in path.lower() for path in still), still)
        self.assertTrue(watch.outside(self.root))
        # Closing the job ends the program that was left.
        self.assertTrue(alive)
        wait_for(lambda: not any(program_path(pid) for pid in alive), 20, "A program was left running.")

    def repo(self):
        """A tiny app with the parts that the build steps look for."""
        repo = self.folder("repo")
        self.git = ["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@example.org"]
        self.git += ["-c", "commit.gpgsign=false"]
        capture(["git", "init", "-q", str(repo)])
        capture([*self.git, "config", "core.autocrlf", "false"])
        self.put(repo, "a.txt", b"one\ntwo\n")
        self.put(repo, "studio-ui/a.js", "x")
        self.put(repo, "Cargo.toml", '[workspace.package]\nversion = "1.0.0"\n')
        for name in (made.PACKER, *made.STUDIO_FILES.values(), *(f"crates/{r}/Cargo.toml" for r in made.ROOTS)):
            self.put(repo, name, f"text of {name}")
        self.commit()
        return repo

    def commit(self):
        capture([*self.git, "add", "."])
        capture([*self.git, "commit", "-qm", "x"])

    def test_export_ignores_line_ending_settings_and_uncommitted_files(self):
        repo = self.repo()
        capture([*self.git, "config", "core.autocrlf", "true"])
        self.put(repo, "uncommitted.txt", "no")
        source = made.export(repo, "HEAD", self.root / "out")
        self.assertEqual((source / "a.txt").read_bytes(), b"one\ntwo\n")
        self.assertNotIn("uncommitted.txt", files(source))
        with self.assertRaisesRegex(BuildError, "new folder"):
            made.export(repo, "HEAD", self.root / "out")

    def test_a_commit_that_cannot_be_packaged_stops_at_once(self):
        repo = self.repo()
        (repo / made.PACKER).unlink()
        self.commit()
        with self.assertRaisesRegex(BuildError, "cannot be packaged"):
            made.export(repo, "HEAD", self.root / "out")
        self.assertFalse((self.root / "out").exists())

    def test_an_edited_source_is_refused_by_every_step(self):
        source = made.export(self.repo(), "HEAD", self.root / "out")
        self.put(source, made.GENERATED + "schema.json", "made by Tauri")
        made.exported(source)
        with self.assertRaisesRegex(BuildError, "not the same"):
            made.exported(source, built=False)
        self.put(source, "studio-ui/extra.js", "x")
        steps = {
            "build": lambda: made.build(source, self.root / "t"),
            "package": lambda: made.package(source, "t", "b", "p", "f", self.root / "d"),
            "manifest": lambda: made.manifest(source, "t", self.root, "b", "p"),
        }
        for name, step in steps.items():
            with self.assertRaisesRegex(BuildError, "not the same", msg=name):
                step()
        (source / "studio-ui/extra.js").unlink()
        self.put(source, "a.txt", "one more line")
        with self.assertRaisesRegex(BuildError, "not the same"):
            made.exported(source)

    def built(self):
        """A source, its build, its inputs and the package they make."""
        source = made.export(self.repo(), "HEAD", self.root / "out")
        target, base, app = (self.folder(name) for name in ("target", "base", "app"))
        programs = {f"{name}.exe": fake_pe(stamp=i) for i, name in enumerate(made.BINARIES)}
        for name, data in programs.items():
            self.put(target, f"release/{name}", data)
            self.put(app, name, data)
        receipt = {**made.exported(source), "toolchain": {}, "programs": {n: sha(app / n) for n in programs}}
        self.put(target, "studio-build.json", json.dumps(receipt))
        for name, place in made.STUDIO_FILES.items():
            self.put(app, name, (source / place).read_bytes())
        obs = self.put(base, "obs-runtime/core/x/x.dll", fake_pe(stamp=9))
        self.put(app, "obs-runtime/core/x/x.dll", obs.read_bytes())
        obs = {"obs-runtime/core/x/x.dll": sha(obs)}
        self.put(base, made.CHECKSUMS, "".join(f"{d}  {n}\n" for n, d in obs.items()))
        with zipfile.ZipFile(self.root / "python.zip", "w") as archive:
            archive.writestr("python.exe", fake_pe(stamp=5))
        self.put(app, "bin/python/python.exe", fake_pe(stamp=5))
        ffmpeg = {name: sha(self.put(app, name, fake_pe(stamp=8))) for name in made.FFMPEG_FILES}
        self.relist(app)
        pins = {"PYTHON_ZIP": sha(self.root / "python.zip"), "OBS_FILES": made.tree_digest(obs)}
        pins |= {"FFMPEG_FILES": ffmpeg, "crates": lambda _: []}
        patch = unittest.mock.patch.multiple(made, **pins)
        patch.start()
        self.addCleanup(patch.stop)
        return source, target, app, base, self.root / "python.zip"

    def relist(self, app):
        rows = [f"{sha(p)}  {n}\n" for n, p in files(app).items() if n != made.CHECKSUMS]
        self.put(app, made.CHECKSUMS, "".join(rows))

    def test_a_true_package_gets_a_manifest(self):
        parts = self.built()
        made.write_manifest(*parts, self.root / "m.json")
        listed = made.read_manifest(self.root / "m.json")
        self.assertEqual({row["component"] for row in listed["files"]}, {"studio", "obs", "python", "ffmpeg"})
        self.assertFalse(any(check_files(parts[2], self.root / "m.json").values()))

    def test_programs_from_another_build_get_no_manifest(self):
        source, target, app, *rest = self.built()
        self.put(app, "logiccut-studio.exe", fake_pe(stamp=77))
        self.relist(app)
        with self.assertRaisesRegex(BuildError, "not from this build.*logiccut-studio.exe"):
            made.manifest(source, target, app, *rest)
        self.put(target, "release/logiccut-studio.exe", fake_pe(stamp=77))
        with self.assertRaisesRegex(BuildError, "changed after it was built"):
            made.manifest(source, target, app, *rest)

    def test_a_stray_changed_or_missing_file_gets_no_manifest(self):
        parts = self.built()
        app = parts[2]
        kept = {name: path.read_bytes() for name, path in files(app).items()}
        for name in ("obs-runtime/core/evil/evil.dll", "bin/python/evil.dll", "README.md", "bin/ffmpeg.exe"):
            self.put(app, name, fake_pe(stamp=3))
            self.relist(app)
            with self.assertRaisesRegex(BuildError, f"not from this build.*{re.escape(name)}"):
                made.manifest(*parts)
            (app / name).unlink()
            if name in kept:
                self.put(app, name, kept[name])
        (app / "bin/python/python.exe").unlink()
        self.relist(app)
        with self.assertRaisesRegex(BuildError, "missing"):
            made.manifest(*parts)

    def test_the_zip_is_made_by_the_python_in_the_package(self):
        source, target, app, base, python_zip = self.built()
        dest, commands = self.root / "dest", []

        def pretend(command, **_):
            commands.append(command)
            if "seed" in command:
                shutil.copytree(app, dest)
            return b""

        ffmpeg = self.folder("ffmpeg", **{f"{n}.exe": fake_pe(stamp=8) for n in ("ffmpeg", "ffprobe")})
        with unittest.mock.patch.object(made, "capture", pretend):
            made.package(source, target, base, python_zip, ffmpeg, dest, self.root / "zip")
            self.assertEqual(commands[-1][0], str(dest / "bin/python/python.exe"))
            self.assertIn("archive", commands[-1])
            self.put(ffmpeg, "ffprobe.exe", fake_pe(stamp=1))
            with self.assertRaisesRegex(BuildError, "reviewed FFmpeg"):
                made.package(source, target, base, python_zip, ffmpeg, self.root / "dest 2")

    def test_only_known_settings_reach_the_build(self):
        names = "RUSTFLAGS CARGO_PROFILE_RELEASE_LTO CL RUSTC_WRAPPER CFLAGS CXXFLAGS CC INCLUDE LIB TAURI_CONFIG"
        names += " BINDGEN_EXTRA_CLANG_ARGS LIBCLANG_PATH RUSTUP_TOOLCHAIN SOMETHING_NEW"
        with unittest.mock.patch.dict(os.environ, dict.fromkeys(names.split(), "mine")):
            env = made.build_environment(self.root / "s", self.root / "t", self.root / "w.exe", 5)
        self.assertNotIn("mine", env.values())
        self.assertEqual((env["RUSTC_WRAPPER"], env["SOURCE_DATE_EPOCH"]), (str(self.root / "w.exe"), "5"))

    def test_the_persons_own_cargo_settings_are_refused(self):
        source = self.folder("source", **{".cargo/config.toml": "[resolver]"})
        made.clean_environment(source)  # The commit's own settings are part of the commit.
        own = self.put(self.root, ".cargo/config.toml", "[build]")
        with self.assertRaisesRegex(BuildError, "own Cargo settings"):
            made.clean_environment(source)
        own.unlink()
        self.put(self.root, "cargo home/config", "[build]")
        home = unittest.mock.patch.dict(os.environ, {"CARGO_HOME": str(self.root / "cargo home")})
        with home, self.assertRaisesRegex(BuildError, "own Cargo settings"):
            made.clean_environment(source)

    def test_a_package_never_takes_its_start_folder_for_the_source(self):
        """Studio looks for its source two folders above the path that was compiled in."""
        crate = self.root / "source/crates/app"
        code = (
            'fn main() { let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."); '
            'println!("{} {}", env!("CARGO_MANIFEST_DIR"), p.canonicalize().is_ok()); }'
        )
        self.put(crate, "main.rs", code)
        wrapper = self.root / "wrapper.exe"
        self.put(self.root, "wrapper.rs", made.WRAPPER)
        capture(["rustc", "-o", str(wrapper), str(self.root / "wrapper.rs")])
        env = {**os.environ, "CARGO_MANIFEST_DIR": str(crate)}
        env |= {"STUDIO_BUILD_SOURCE": str(self.root / "source"), "STUDIO_BUILD_MAPS": f"{self.root}=/x"}
        start = self.root / "a package"
        start.mkdir()
        said = {}
        for name in ("studio_app", "logiccut_studio"):
            program = self.root / f"{name}.exe"
            command = [str(wrapper), "rustc", "--crate-name", name, "-o", str(program), str(crate / "main.rs")]
            subprocess.run(command, env=env, check=True, capture_output=True, creationflags=NO_WINDOW)
            run = subprocess.run([str(program)], cwd=start, check=True, capture_output=True, creationflags=NO_WINDOW)
            said[name] = run.stdout.decode().strip()
        self.assertEqual(said["studio_app"], "<build>/crates/app false")
        self.assertEqual(said["logiccut_studio"], "crates/app true")

    def test_each_shipped_library_has_its_own_entry(self):
        want = {"libcrypto-3.dll": "openssl", "libssl-3.dll": "openssl", "sqlite3.dll": "sqlite"}
        want |= {"libffi-8.dll": "ffi", "libtommath.dll": "tommath", "vcruntime140_1.dll": "vcruntime"}
        want |= {"python314.dll": "python"}
        self.assertEqual({name: component_of(f"bin/python/{name}") for name in want}, want)
        self.assertIsNone(component_of("surprise.dll"))
        self.assertLessEqual(set(want.values()), made.COMPONENTS.keys())

    def test_nothing_is_ever_replaced(self):
        file = self.put(self.root, "keep.json", "mine")
        with self.assertRaises(BuildError):
            write_new(file, "new")
        self.assertEqual(file.read_text(), "mine")

    def test_a_link_is_refused(self):
        base, other = self.folder("app", a="1"), self.folder("other", secret="s")
        link = base / "link"
        subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(other)], capture_output=True, check=True)
        self.addCleanup(link.rmdir)
        with self.assertRaisesRegex(BuildError, "link"):
            files(base)


# --- command line ---------------------------------------------------------


def show(items, limit=12):
    for item in items[:limit]:
        print("  ", item if isinstance(item, str) else " | ".join(map(str, item.values())))
    if len(items) > limit:
        print(f"   and {len(items) - limit} more")


def report_compare(args):
    result = compare(args.a, args.b)
    print(result["same"], "files are the same,", len(result["different"]), "differ.")
    show([f"{row['path']} | {'; '.join(row['why'])}" for row in result["different"]], 40)
    show([f"Only in the first: {name}" for name in result["onlyInFirst"]])
    show([f"Only in the second: {name}" for name in result["onlyInSecond"]])
    return result, result["identical"]


def report_files(args):
    result = check_files(args.package, args.manifest)
    passed = not any(result.values())
    print("The package matches its manifest." if passed else json.dumps(result, indent=2))
    return result, passed


def report_scan(args):
    result = scan(args.package, args.source, args.word)
    print(f"Searched {result['packageFiles']} files in the package and {result['interfaceFiles']} interface files.")
    if result["notSearched"]:
        print("Too short or too common to search for:", ", ".join(result["notSearched"]))
    for key, title in (
        ("private", "Private text to remove"),
        ("credits", "Credits and examples, reviewed"),
        ("others", "In known files from other projects, for information"),
    ):
        print(f"{title}: {len(result[key])}")
        show(result[key])
    return result, not result["private"]


def report_libraries(args):
    result = libraries(args.package)
    for name, users in result["missing"].items():
        print(f"{name}: needed to start {len(users['start'])} files, and later by {len(users['later'])}")
        show(users["start"] or users["later"], 4)
    passed = not any(users["start"] for users in result["missing"].values())
    print("Every library is in the package or in Windows." if passed else "A new PC may not have these libraries.")
    return result, passed


def report_run(args):
    result = run(args.package, args.scratch, args.hide, args.window)
    print(json.dumps(result, indent=2))
    return result, result["passed"]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    steps = parser.add_subparsers(dest="step", required=True)

    def add(name, action, *needed):
        step = steps.add_parser(name)
        step.set_defaults(action=action)
        for option in needed:
            step.add_argument("--" + option, required=True)
        step.add_argument("--out", help="Also save the result in this new file")
        return step

    add("compare", report_compare, "a", "b")
    add("files", report_files, "package", "manifest")
    step = add("scan", report_scan, "package", "source")
    step.add_argument("--word", action="append", default=[], help="Another private name to look for")
    add("libraries", report_libraries, "package")
    step = add("run", report_run, "package", "scratch")
    step.add_argument("--hide", action="append", default=[], help="Rename this build folder during the run")
    step.add_argument("--window", action="store_true", help="Also use the hidden desktop window. Needs Playwright")
    steps.add_parser("test")
    args = parser.parse_args()
    if args.step == "test":
        tests = unittest.defaultTestLoader.loadTestsFromTestCase(Checks)
        return unittest.TextTestRunner().run(tests).wasSuccessful()
    result, passed = args.action(args)
    if args.out:
        write_new(args.out, json.dumps(result, indent=2) + "\n")
    return passed


if __name__ == "__main__":
    try:
        sys.exit(0 if main() else 1)
    except BuildError as problem:
        sys.exit(str(problem))
