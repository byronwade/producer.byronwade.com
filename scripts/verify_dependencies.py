"""Check what Studio depends on, using only what is already on this PC.

    python scripts/verify_dependencies.py advisories --source FOLDER [--deny] [--allow-old-list]
    python scripts/verify_dependencies.py notices    --manifest FILE --package FOLDER [--draft NEW_FILE]
    python scripts/verify_dependencies.py tools      [--package FOLDER] [--library FOLDER] [--try]
    python scripts/verify_dependencies.py test

Nothing goes online. The advisory list is the copy that cargo-deny or cargo-audit left on
this PC, so newer problems are not known. See docs/Building.md.
"""

from __future__ import annotations

import argparse
from datetime import date, datetime, timezone
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
import unittest.mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_manifest as made  # noqa: E402
from build_manifest import BuildError, NO_WINDOW, capture, require, text_of, write_new  # noqa: E402

OLD_YEARS = 4
# A list older than this says little about today's problems.
LIST_DAYS = 30


# --- versions -------------------------------------------------------------


def version_key(text):
    """Order versions the way Cargo does. A pre-release comes before its release."""
    main, _, before = text.strip().split("+")[0].partition("-")
    numbers = [int(part) for part in main.split(".")]
    numbers += [0] * (3 - len(numbers))
    parts = [(0, int(p), "") if p.isdigit() else (1, 0, p) for p in before.split(".")] if before else []
    return (*numbers, 0 if before else 1, parts)


def upper(text, sign):
    numbers = [int(part) for part in text.split("-")[0].split("+")[0].split(".")]
    if sign == "~":
        at = min(1, len(numbers) - 1)
    else:
        at = next((i for i, number in enumerate(numbers) if number), len(numbers) - 1)
    return ".".join(map(str, [*numbers[:at], numbers[at] + 1]))


def meets(version, rule):
    """Does a version fit a Cargo rule such as ">= 1.2, < 2"?"""
    have = version_key(version)
    for part in rule.split(","):
        match = re.fullmatch(r"\s*(>=|<=|>|<|=|\^|~)?\s*([0-9][\w.+-]*)\s*", part)
        require(match, f"Cannot read the version rule {rule!r}.")
        sign, wanted = match[1] or "^", version_key(match[2])
        if sign in "^~":
            good = wanted <= have < version_key(upper(match[2], sign))
        else:
            tests = {">=": have >= wanted, "<=": have <= wanted, ">": have > wanted, "<": have < wanted}
            good = tests.get(sign, have == wanted)
        if not good:
            return False
    return True


# --- advisories -----------------------------------------------------------


def advisory_list():
    """The newest list on this PC by the date of its last change, not by the date of its folder."""
    places = [*(made.cargo_home() / "advisory-dbs").glob("*"), made.cargo_home() / "advisory-db"]
    found = []
    for path in places:
        if (path / "crates").is_dir():
            stamp = capture(["git", "-C", str(path), "show", "-s", "--format=%ct %cs %H"]).decode().split()
            found.append((int(stamp[0]), stamp[1], stamp[2], path))
    require(found, "There is no advisory list on this PC. Known problems were not checked.")
    _, day, commit, path = max(found)
    return path, day, commit


def read_advisories(folder):
    """Every advisory. One that cannot be read stops the check instead of being skipped."""
    rows = {}
    for path in sorted(Path(folder).glob("crates/*/*.md")):
        match = re.match(r"\s*```toml\r?\n(.*?)\r?\n```", text_of(path), re.S)
        require(match, f"Cannot read the advisory {path.name}.")
        data = tomllib.loads(match[1])
        info, versions = data["advisory"], data.get("versions", {})
        if "withdrawn" in info:
            continue
        rows.setdefault(info["package"], []).append(
            {
                "id": info["id"],
                "kind": info.get("informational", "security problem"),
                "title": next(iter(re.findall(r"^#\s+(.+)$", text_of(path), re.M)), ""),
                "safe": [*versions.get("patched", []), *versions.get("unaffected", [])],
                "fixed": versions.get("patched", []),
                "systems": data.get("affected", {}).get("os", []),
            }
        )
    require(rows, "The advisory list is empty. Known problems were not checked.")
    return rows


def known_problems(crates, advisories):
    found = []
    for crate in crates:
        for item in advisories.get(crate["name"], []):
            if any(meets(crate["version"], rule) for rule in item["safe"]):
                continue
            if item["systems"] and "windows" not in item["systems"]:
                continue
            found.append(
                {
                    "crate": f"{crate['name']} {crate['version']}",
                    "use": crate["use"],
                    **{key: item[key] for key in ("id", "kind", "title", "fixed")},
                }
            )
    return found


def index_folder():
    found = sorted((made.cargo_home() / "registry/index").glob("*/.cache"))
    return found[0] if found else None


def index_rows(name, folder):
    """What the crates.io index on this PC says about each version of a crate."""
    name = name.lower()
    place = {1: "1", 2: "2", 3: f"3/{name[0]}"}.get(len(name), f"{name[:2]}/{name[2:4]}")
    path = Path(folder) / place / name
    if not path.is_file():
        return []
    rows = []
    for part in path.read_bytes().split(b"\0"):
        if part.startswith(b"{"):
            rows.append(json.loads(part))
    return rows


def upkeep(crates, folder, today):
    """Withdrawn versions, and crates with no new version for years."""
    withdrawn, old, unknown = [], [], []
    for crate in crates:
        label = f"{crate['name']} {crate['version']}"
        # Only crates.io has an index here. A crate from anywhere else counts as not checked.
        rows = index_rows(crate["name"], folder) if folder and crate["origin"] == "crates.io" else []
        mine = next((row for row in rows if row["vers"].split("+")[0] == crate["version"].split("+")[0]), None)
        if not mine:
            unknown.append(label)
            continue
        if mine["yanked"]:
            withdrawn.append(label)
        times = [row["pubtime"][:10] for row in rows if row.get("pubtime")]
        if times and (today - date.fromisoformat(max(times))).days > OLD_YEARS * 365.25:
            old.append({"crate": label, "use": crate["use"], "last": max(times)})
    return {"withdrawn": withdrawn, "old": sorted(old, key=lambda r: r["last"]), "unknown": unknown}


def deny_ids(source, database):
    """The same question put to cargo-deny, offline, with private copies of its inputs."""
    require(shutil.which("cargo-deny"), "cargo-deny is not on this PC. Leave out --deny.")
    with tempfile.TemporaryDirectory(prefix="studio-deny-") as folder:
        copy = Path(folder) / "dbs" / Path(database).name
        shutil.copytree(database, copy)
        config = Path(folder) / "deny.toml"
        config.write_text(
            f'[graph]\ntargets = ["{made.TARGET}"]\n[advisories]\n'
            f"db-path = '{copy.parent}'\nmaximum-db-staleness = 'P10Y'\n"
            "yanked = 'warn'\nunmaintained = 'all'\nunsound = 'all'\n",
            encoding="utf-8",
        )
        # Only the Windows part of the tree. The rest is not on this PC and is not shipped.
        tree = Path(folder) / "tree.json"
        tree.write_text(json.dumps(made.metadata(source)), encoding="utf-8")
        command = ["cargo-deny", "--offline", "--locked", "--format", "json", "check"]
        command += ["--metadata-path", str(tree), "--config", str(config), "--disable-fetch", "advisories"]
        done = subprocess.run(
            command, cwd=source, capture_output=True, stdin=subprocess.DEVNULL, creationflags=NO_WINDOW
        )
    lines = [json.loads(line) for line in done.stderr.decode("utf-8", "replace").splitlines() if line.startswith("{")]
    require(any(line["type"] == "summary" for line in lines), done.stderr.decode("utf-8", "replace")[-600:])
    ids = {(line["fields"].get("advisory") or {}).get("id") for line in lines if line["type"] == "diagnostic"}
    return ids - {None}


def check_advisories(source, deny=False, today=None):
    today = today or datetime.now(timezone.utc).date()
    folder, day, commit = advisory_list()
    crates = [c for c in made.crates(source) if c["origin"] != "this commit"]
    age = (today - date.fromisoformat(day)).days
    report = {
        "online": False,
        "listCommit": commit,
        "listDate": day,
        "listAgeDays": age,
        "listTooOld": age > LIST_DAYS,
        "crates": len(crates),
        "problems": known_problems(crates, read_advisories(folder)),
        **upkeep(crates, index_folder(), today),
        "notCovered": ["OBS Studio", "Chromium Embedded Framework", "Qt", "Python and OpenSSL", "FFmpeg", "three.js"],
    }
    if deny:
        ours = {row["id"] for row in report["problems"]}
        theirs = deny_ids(source, folder)
        report["cargoDeny"] = {
            "agrees": ours == theirs,
            "onlyHere": sorted(ours - theirs),
            "onlyThere": sorted(theirs - ours),
        }
    return report


# --- notices --------------------------------------------------------------


def draft_notices(manifest):
    """Lines to review and add to the notices. A line with a doubt in it does not count as a credit."""
    lines = ["## Programs and libraries", ""]
    for item in manifest["components"]:
        if item["id"] != "studio":
            license_name = item["license"] or "license not known"
            sure = item["version"] and item["license"] and item["basis"].startswith("license text")
            doubt = "" if sure else " Version and license to be confirmed."
            lines.append(f"- {item['name']} {item['version'] or 'VERSION'}: {license_name}.{doubt}")
    lines += ["", "## Rust crates in the two programs", ""]
    for crate in manifest["crates"]:
        if crate["origin"] != "this commit" and crate["use"] != "build only":
            license_name = crate["license"] or "license not known, to be confirmed"
            lines.append(f"- {crate['name']} {crate['version']}: {license_name}. {crate['repository']}".rstrip())
    return "\n".join(lines) + "\n"


# --- optional tools -------------------------------------------------------


def registry_text(root, path, name):
    import winreg

    try:
        with winreg.OpenKey(getattr(winreg, root), path) as key:
            return str(winreg.QueryValueEx(key, name)[0])
    except OSError:
        return ""


def tool(name, need, state, detail, help_text):
    return {"name": name, "need": need, "state": state, "detail": detail, "help": "" if state == "ready" else help_text}


def find_webview():
    key = r"SOFTWARE\{}Microsoft\EdgeUpdate\Clients\{{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}}"
    places = [("HKEY_LOCAL_MACHINE", "WOW6432Node\\"), ("HKEY_LOCAL_MACHINE", ""), ("HKEY_CURRENT_USER", "")]
    found = next(
        (v for root, part in places if (v := registry_text(root, key.format(part), "pv")) not in ("", "0.0.0.0")), ""
    )
    help_text = "Install the WebView2 Runtime from Microsoft. Studio's window cannot open without it."
    return tool("Microsoft WebView2", "needed", "ready" if found else "missing", found, help_text)


def find_runtime(system):
    names = ("vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll")
    missing = [name for name in names if not (system / name).is_file()]
    help_text = "Install the Microsoft Visual C++ Redistributable for x64. Capture and the assistant connector need it."
    return tool("Visual C++ runtime", "needed", "missing" if missing else "ready", ", ".join(missing), help_text)


def find_blender(programs, library):
    """The same places and versions that Studio looks in."""
    found = [
        f"5.{n}" for n in range(9, -1, -1) if (programs / f"Blender Foundation/Blender 5.{n}/blender.exe").is_file()
    ]
    own = library / "companions/blender-5.2.6" if library else None
    if own and (own / "studio-verified.sha256").is_file():
        found.append("Studio's own copy, 5.2.6")
    help_text = "Install Blender 5 in its normal place, then open Studio again. Only 3D scenes need it."
    return tool("Blender", "optional", "ready" if found else "missing", ", ".join(found), help_text)


def speech():
    """No part of this version reads a speech model, so nothing is looked for and nothing is ready."""
    state = "not in this version"
    return tool(
        "Speech model", "not used", state, "", "There is nothing to set up. This version cannot caption speech."
    )


# name, FFmpeg encoder, OBS plug-in, driver files
ENCODERS = [
    ("NVIDIA encoder", "h264_nvenc", "obs-nvenc", ["nvEncodeAPI64.dll"]),
    ("AMD encoder", "h264_amf", "enc-amf", ["amfrt64.dll"]),
    ("Intel encoder", "h264_qsv", "obs-qsv11", ["libmfxhw64.dll", "libmfx64-gen.dll"]),
]


def try_encoder(ffmpeg, encoder):
    """Encode ten small frames. A listed encoder can still fail on this graphics card."""
    command = [
        str(ffmpeg),
        "-v",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=640x360:r=30",
        "-frames:v",
        "10",
    ]
    command += ["-pix_fmt", "nv12", "-c:v", encoder, "-f", "null", "-"]
    try:
        capture(command, timeout=60)
        return True
    except (BuildError, subprocess.TimeoutExpired):
        return False


def find_encoders(package, system, attempt):
    ffmpeg = Path(package) / "bin/ffmpeg.exe" if package else None
    listed = capture([str(ffmpeg), "-v", "quiet", "-encoders"], timeout=60).decode() if ffmpeg else ""
    # Newer drivers keep these files in the driver store and not in System32.
    store = system / "DriverStore/FileRepository"
    rows = []
    for name, encoder, plugin, drivers in ENCODERS:
        driver = any((system / d).is_file() or any(store.glob(f"*/{d}")) for d in drivers)
        parts = ["driver found" if driver else "no driver"]
        if package:
            parts.append("in FFmpeg" if f" {encoder} " in listed else "not in FFmpeg")
            parts.append(
                "OBS plug-in found" if any(Path(package).glob(f"obs-runtime/**/{plugin}*.dll")) else "no OBS plug-in"
            )
        state = "missing"
        if driver:
            state = "not tried"
            if attempt and ffmpeg:
                works = try_encoder(ffmpeg, encoder)
                state = "ready" if works else "does not work"
                parts.append("encoded a short test in FFmpeg" if works else "failed a short test in FFmpeg")
        help_text = (
            "Update the graphics driver from the maker of your card. Studio uses the processor (x264) without it."
        )
        if state == "not tried":
            help_text = "Run this check again with --package and --try to test it."
        rows.append(tool(name, "optional", state, ", ".join(parts), help_text))
    return rows


def check_tools(package=None, library=None, attempt=False):
    require(os.name == "nt", "This check needs Windows.")
    system = Path(os.environ["SYSTEMROOT"]) / "System32"
    programs = Path(os.environ["PROGRAMFILES"])
    return [
        find_webview(),
        find_runtime(system),
        find_blender(programs, Path(library) if library else None),
        speech(),
        *find_encoders(package, system, attempt),
    ]


# --- tests ----------------------------------------------------------------


class Checks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="verify dependencies ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def put(self, path, text=""):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(text if isinstance(text, bytes) else text.encode())
        return file

    def advisory(self, name, body, number=1):
        text = f'```toml\n[advisory]\nid = "TEST-{number}"\npackage = "{name}"\n{body}\n```\n\n# Something is wrong\n'
        self.put(f"db/crates/{name}/TEST-{number}.md", text)

    @staticmethod
    def crate(name, version):
        return {"name": name, "version": version, "use": "in the programs", "origin": "crates.io"}

    def test_version_rules(self):
        yes = [
            ("1.2.3", ">= 1.2.3"),
            ("1.10.0", "> 1.9.9"),
            ("0.3.9", "^0.3.1"),
            ("1.9.0", "^1.2"),
            ("1.2.9", "~1.2.3"),
        ]
        yes += [("2.0.0", ">=1, <3"), ("0.0.3", "^0.0.3"), ("1.0.0", "> 1.0.0-rc.9"), ("1.0.0+build", "=1.0.0")]
        no = [("1.2.2", ">= 1.2.3"), ("0.4.0", "^0.3.1"), ("2.0.0", "^1.2"), ("1.3.0", "~1.2.3"), ("3.0.0", ">=1, <3")]
        no += [("0.0.4", "^0.0.3"), ("1.0.0-rc.2", ">= 1.0.0"), ("1.0.0-rc.2", "> 1.0.0-rc.10")]
        for version, rule in yes:
            self.assertTrue(meets(version, rule), (version, rule))
        for version, rule in no:
            self.assertFalse(meets(version, rule), (version, rule))
        with self.assertRaises(BuildError):
            meets("1.0.0", "newest")

    def test_only_affected_versions_are_reported(self):
        self.advisory("wobble", '[versions]\npatched = [">= 2.1.0"]\nunaffected = ["< 1.0.0"]')
        table = read_advisories(self.root / "db")
        for version, bad in (("2.0.9", True), ("2.1.0", False), ("0.9.0", False), ("1.0.0", True)):
            self.assertEqual(bool(known_problems([self.crate("wobble", version)], table)), bad, version)
        self.assertEqual(known_problems([self.crate("other", "1.0.0")], table), [])

    def test_abandoned_withdrawn_and_other_systems(self):
        self.advisory("quiet", 'informational = "unmaintained"\n[versions]\npatched = []', 1)
        self.advisory("recalled", 'withdrawn = "2025-01-01"\n[versions]\npatched = []', 2)
        self.advisory("elsewhere", '[affected]\nos = ["linux"]\n[versions]\npatched = []', 3)
        crates = [self.crate(name, "1.0.0") for name in ("quiet", "recalled", "elsewhere")]
        found = known_problems(crates, read_advisories(self.root / "db"))
        self.assertEqual([(row["crate"], row["kind"]) for row in found], [("quiet 1.0.0", "unmaintained")])

    def test_a_broken_or_missing_list_is_not_a_pass(self):
        (self.root / "db/crates").mkdir(parents=True)
        with self.assertRaisesRegex(BuildError, "not checked"):
            read_advisories(self.root / "db")
        self.put("db/crates/x/TEST-9.md", "no details")
        with self.assertRaisesRegex(BuildError, "Cannot read"):
            read_advisories(self.root / "db")
        empty = unittest.mock.patch.dict(os.environ, {"CARGO_HOME": str(self.root / "none")})
        with empty, self.assertRaisesRegex(BuildError, "not checked"):
            advisory_list()

    def saved_list(self, name, day):
        self.put(f"cargo/advisory-dbs/{name}/crates/x/TEST-1.md", (self.root / "db/crates/x/TEST-1.md").read_bytes())
        folder = str(self.root / "cargo/advisory-dbs" / name)
        git = ["git", "-C", folder, "-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"]
        capture(["git", "init", "-q", folder])
        capture([*git, "add", "."])
        times = {"GIT_COMMITTER_DATE": f"{day}T12:00:00Z", "GIT_AUTHOR_DATE": f"{day}T12:00:00Z"}
        capture([*git, "commit", "-qm", "x"], env={**os.environ, **times})

    def test_the_newest_list_is_used_and_an_old_one_does_not_pass(self):
        self.advisory("x", "[versions]\npatched = []")
        self.saved_list("new", "2026-12-01")
        self.saved_list("old", "2023-01-01")  # Its folder is the one that changed last.
        home = unittest.mock.patch.dict(os.environ, {"CARGO_HOME": str(self.root / "cargo")})
        crates = unittest.mock.patch.object(made, "crates", return_value=[])
        with home, crates:
            report = check_advisories("source", today=date(2026, 12, 20))
            self.assertEqual((report["listDate"], report["listTooOld"]), ("2026-12-01", False))
            self.assertTrue(advisories_pass(report))
            report = check_advisories("source", today=date(2027, 2, 1))
        self.assertFalse(advisories_pass(report))
        self.assertTrue(advisories_pass(report, allow_old=True))

    def test_a_crate_from_git_is_not_called_crates_io_or_checked(self):
        place = "git+https://example.org/fork#abc"
        self.assertEqual(made.origin_of({"source": place}), place)
        self.assertEqual(made.origin_of({"source": None}), "this commit")
        known = "registry+https://github.com/rust-lang/crates.io-index"
        self.assertEqual(made.origin_of({"source": known}), "crates.io")
        crate = self.crate("fork", "1.0.0") | {"origin": place}
        self.assertEqual(upkeep([crate], self.root, date(2026, 1, 1))["unknown"], ["fork 1.0.0"])

    def test_withdrawn_old_and_unknown_crates(self):
        def index(place, *rows):
            self.put(
                f"index/{place}",
                b"\1\2etag\0" + b"".join(v.encode() + b"\0" + json.dumps(r).encode() + b"\0" for v, r in rows),
            )

        def row(version, time, yanked=False):
            return version, {"vers": version, "yanked": yanked, "pubtime": time + "T00:00:00Z"}

        index("st/al/stale", row("1.0.0", "2018-03-01"))
        index("3/f/fix", row("1.0.0", "2018-03-01", True), row("1.0.1", "2026-01-01"))
        crates = [self.crate("stale", "1.0.0"), self.crate("fix", "1.0.0"), self.crate("absent", "1.0.0")]
        result = upkeep(crates, self.root / "index", date(2026, 6, 1))
        self.assertEqual(result["withdrawn"], ["fix 1.0.0"])
        self.assertEqual([item["crate"] for item in result["old"]], ["stale 1.0.0"])
        self.assertEqual(result["unknown"], ["absent 1.0.0"])

    def shipped(self):
        parts = [("q", "Lib Q", "", ""), ("r", "Lib R", "2.0", "Zlib"), ("s", "Lib S", "", "MIT")]
        keys = ("id", "name", "version", "license")
        components = [dict(zip(keys, part), basis="general knowledge") for part in parts]
        crate = self.crate("windows", "1.0.0") | {"license": "MIT OR Apache-2.0", "repository": "", "sha256": "1"}
        tool_only = self.crate("helper", "1.0.0") | {"license": "MIT", "sha256": "1", "use": "build only"}
        return {"components": components, "crates": [crate, tool_only]}

    def kinds(self, notices, held=("MIT", "Zlib")):
        found = made.problems(*self.shipped().values(), notices, set(held))
        return {row["kind"]: row["items"] for row in found}

    def test_a_name_in_passing_is_not_a_credit(self):
        line = "no line in the notices with this name, version and license"
        everything = ["Lib Q", "Lib R 2.0", "Lib S", "windows 1.0.0"]
        self.assertEqual(self.kinds("No Lib R and no Lib S here. A portable Windows app.")[line], everything)
        self.assertEqual(self.kinds("- Lib R 1.9: Zlib.\n- Lib R 2.0: MIT.")[line], everything)

    def test_a_draft_does_not_count_until_it_is_reviewed(self):
        draft = draft_notices(self.shipped())
        self.assertNotIn("helper", draft)
        found = self.kinds(draft)
        self.assertEqual(found["version not known"], ["Lib Q", "Lib S"])
        self.assertEqual(found["license not known"], ["Lib Q"])

    def test_reviewed_notices_with_the_license_texts_pass(self):
        done = "- Lib Q 3.1: Zlib. Seen in its source.\n- Lib R 2.0: Zlib.\n- Lib S 7: MIT.\n"
        done += "- windows 1.0.0: MIT OR Apache-2.0. https://example.org\n"
        self.assertEqual(self.kinds(done), {})
        self.assertEqual(self.kinds(done, ["MIT"]), {"license text not in the package": ["Zlib (for Lib Q)"]})

    def test_license_rules(self):
        cases = {"MIT OR Apache-2.0": True, "MIT/Apache-2.0": True, "MIT AND ISC": False, "ISC": False, "": False}
        cases |= {"(ISC OR MIT) AND Zlib": True, "(ISC OR MIT) AND NCSA": False, "Something new": False}
        for rule, good in cases.items():
            self.assertEqual(made.license_ready(rule, {"MIT", "Zlib"}), good, rule)

    def test_only_a_license_text_counts_as_held(self):
        self.put("app/THIRD_PARTY_NOTICES.md", "Qt uses the MIT and Zlib licenses.")
        self.assertEqual(made.held_licenses(self.root / "app"), set())
        self.put(
            "app/licenses/zlib.txt", "This software is provided 'as-is',\n without any express or implied warranty."
        )
        self.assertEqual(made.held_licenses(self.root / "app"), {"Zlib"})

    def test_problems_come_from_the_package_and_not_from_the_saved_list(self):
        self.put("app/THIRD_PARTY_NOTICES.md", "Nothing yet.")
        listed = self.shipped() | {"format": made.FORMAT, "problems": []}
        self.put("m.json", json.dumps(listed | {"seal": made.seal(listed)}))
        self.assertTrue(notices_of(self.root / "m.json", self.root / "app")[1])

    def test_blender_uses_the_versions_studio_uses(self):
        self.put("Programs/Blender Foundation/Blender 4.5/blender.exe")
        self.assertEqual(find_blender(self.root / "Programs", None)["state"], "missing")
        self.assertTrue(find_blender(self.root / "Programs", None)["help"])
        self.put("Programs/Blender Foundation/Blender 5.1/blender.exe")
        self.assertEqual(find_blender(self.root / "Programs", None)["detail"], "5.1")
        self.assertEqual(find_blender(self.root / "Programs", None)["help"], "")

    def test_speech_is_never_ready_in_a_version_without_it(self):
        with unittest.mock.patch.dict(os.environ, {"LOGICCUT_PYTHON": sys.executable}):
            row = speech()
        self.assertEqual((row["state"], row["need"]), ("not in this version", "not used"))
        self.assertNotIn("LOGICCUT", row["help"])

    def test_a_missing_runtime_and_driver_are_explained(self):
        self.put("System32/vcruntime140.dll")
        runtime = find_runtime(self.root / "System32")
        self.assertEqual((runtime["state"], runtime["detail"]), ("missing", "vcruntime140_1.dll, msvcp140.dll"))
        self.put("System32/DriverStore/FileRepository/nv1/nvEncodeAPI64.dll")
        rows = {row["name"]: row["state"] for row in find_encoders(None, self.root / "System32", False)}
        self.assertEqual(rows, {"NVIDIA encoder": "not tried", "AMD encoder": "missing", "Intel encoder": "missing"})


# --- command line ---------------------------------------------------------


def report_advisories(args):
    result = check_advisories(args.source, args.deny)
    print(
        f"No online check was done. The list on this PC is from {result['listDate']}, {result['listAgeDays']} days old."
    )
    print(f"Checked {result['crates']} crates.")
    for row in result["problems"]:
        fix = f"fixed in {', '.join(row['fixed'])}" if row["fixed"] else "no fixed version"
        print(f"  {row['crate']} | {row['kind']} | {row['id']} | {row['title']} | {fix} | {row['use']}")
    print("Withdrawn versions:", ", ".join(result["withdrawn"]) or "none")
    print(
        f"No new version for {OLD_YEARS} years, as far as this PC knows: {len(result['old'])}. "
        "Old is not the same as unsafe."
    )
    for row in result["old"]:
        print(f"  {row['crate']} | last {row['last']} | {row['use']}")
    if result["unknown"]:
        print("Not in the index on this PC:", ", ".join(result["unknown"]))
    print("Not covered by this list:", ", ".join(result["notCovered"]))
    if "cargoDeny" in result:
        print("cargo-deny agrees." if result["cargoDeny"]["agrees"] else f"cargo-deny differs. {result['cargoDeny']}")
    if result["listTooOld"]:
        print(f"The list is more than {LIST_DAYS} days old. Update it, or use --allow-old-list and say so.")
    return result, advisories_pass(result, args.allow_old_list)


def advisories_pass(result, allow_old=False):
    agrees = result.get("cargoDeny", {}).get("agrees", True)
    found = result["problems"] or result["withdrawn"] or result["unknown"]
    return agrees and not found and (allow_old or not result["listTooOld"])


def notices_of(path, package):
    listed = made.read_manifest(path)
    return listed, made.package_problems(package, listed)


def report_notices(args):
    listed, found = notices_of(args.manifest, args.package)
    made.show_problems(found)
    if args.draft:
        write_new(args.draft, draft_notices(listed))
    print("The notices are not complete." if found else "The notices cover everything in the manifest.")
    return found, not found


def report_tools(args):
    result = check_tools(args.package, args.library, args.attempt)
    for row in result:
        print(f"{row['name']} ({row['need']}): {row['state']}. {row['detail']}".rstrip(". ") + ".")
        if row["help"]:
            print("  ", row["help"])
    return result, all(row["state"] == "ready" for row in result if row["need"] == "needed")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    steps = parser.add_subparsers(dest="step", required=True)
    step = steps.add_parser("advisories")
    step.set_defaults(action=report_advisories)
    step.add_argument("--source", required=True)
    step.add_argument("--allow-old-list", action="store_true", help=f"Accept a list older than {LIST_DAYS} days")
    step.add_argument("--deny", action="store_true", help="Compare the answer with cargo-deny")
    step.add_argument("--out", help="Also save the result in this new file")
    step = steps.add_parser("notices")
    step.set_defaults(action=report_notices)
    step.add_argument("--manifest", required=True)
    step.add_argument("--package", required=True)
    step.add_argument("--draft", help="Write missing notices to this new file for review")
    step.add_argument("--out", help="Also save the result in this new file")
    step = steps.add_parser("tools")
    step.set_defaults(action=report_tools)
    step.add_argument("--package", help="Also look for encoders in this package")
    step.add_argument("--library", help="Studio library that may hold Studio's own Blender")
    step.add_argument("--try", dest="attempt", action="store_true", help="Test each graphics encoder for a moment")
    step.add_argument("--out", help="Also save the result in this new file")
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
