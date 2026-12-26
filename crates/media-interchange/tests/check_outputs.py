"""Independent check of the files this crate writes. Shares no code with it.

    cargo build --release && python tests/check_outputs.py

Rebuilds each clip's position and source from the written file and compares them with a table worked out
by hand. Also checks the published rules: Apple's FCPXML 1.10 child order and attributes, the FCP7 XML
element lists, OTIO schema fields and CMX3600 columns. It does not open any editor.
"""
import json, pathlib, re, subprocess, sys, tempfile, time
import xml.etree.ElementTree as ET
from fractions import Fraction as F
from urllib.parse import unquote

HERE = pathlib.Path(__file__).parent
EXE = HERE.parent / "target/release/media-interchange.exe"
FRAME = F(1001, 30000)
START = 107892
DAY = START * 24  # Timecode starts again at midnight.
# name: (track, position, length, first source frame, speed), at 29.97, with source timecode counted in.
PICTURE = {
    "Opening": ("V1", 0, 100, 215834, 1),
    "Street 日本": ("V1", 100, 150, 200, 1),
    "Fast": ("V1", 300, 50, 216784, 2),
    "Overlay": ("V2", 20, 60, 500, 1),
}
SOUND = ("A1", 0, 100, 215834, 1)
EDL = {"Opening": ("V1", 0, 90, 215834, 1), "Street 日本": ("V1", 90, 160, 190, 1), "Fast": ("V1", 300, 50, 216784, 2)}
PATHS = {"C:/Müller & Søn/Take 1.mov", "C:/Media/日本.mov"}
checks = 0


def ok(condition, message):
    global checks
    checks += 1
    if not condition:
        sys.exit(f"FAILED: {message}")


def run(source, out, **settings):
    p = subprocess.run([EXE, "interchange", out], input=json.dumps({"source": str(source), **settings}).encode(), capture_output=True)
    result = json.loads(p.stdout)
    ok(p.returncode == 0, f"{source}: {result.get('error')}")
    return result


def frames(seconds):
    n = seconds / FRAME
    ok(n.denominator == 1, f"{seconds} is not on a frame")
    return int(n)


def url_path(url):
    return re.sub(r"^file://(localhost)?/(?=[A-Za-z]:)", "", unquote(url, errors="strict"))


# ---- OTIO: fields from the published serialized schema ----
ITEM = {"name", "metadata", "source_range", "effects", "markers", "enabled"}
OTIO = {
    "Timeline.1": {"name", "metadata", "global_start_time", "tracks"},
    "Stack.1": ITEM | {"children"},
    "Track.1": ITEM | {"children", "kind"},
    "Clip.2": ITEM | {"media_references", "active_media_reference_key"},
    "Gap.1": ITEM,
    "Transition.1": {"name", "metadata", "in_offset", "out_offset", "transition_type"},
    "Marker.2": {"name", "metadata", "color", "marked_range", "comment"},
    "LinearTimeWarp.1": {"name", "metadata", "effect_name", "time_scalar"},
    "FreezeFrame.1": {"name", "metadata", "effect_name", "time_scalar"},
    "ExternalReference.1": {"name", "metadata", "available_range", "target_url"},
    "MissingReference.1": {"name", "metadata", "available_range"},
    "RationalTime.1": {"value", "rate"},
    "TimeRange.1": {"start_time", "duration"},
}


def otio(text):
    def walk(v):
        if isinstance(v, dict):
            if "OTIO_SCHEMA" in v:
                extra = v.keys() - {"OTIO_SCHEMA"} - OTIO[v["OTIO_SCHEMA"]]
                ok(not extra, f"{v['OTIO_SCHEMA']} has unknown fields {extra}")
            for k, x in v.items():
                if k != "metadata":
                    walk(x)
        elif isinstance(v, list):
            for x in v:
                walk(x)

    def sec(t):
        rate = min([F(24000, 1001), F(30000, 1001), F(24), F(25), F(30)], key=lambda r: abs(float(r) - t["rate"]))
        ok(isinstance(t["value"], float) and t["value"].is_integer(), "OTIO values are whole frames stored as decimals")
        return F(int(t["value"])) / rate

    doc = json.loads(text)
    walk(doc)
    ok(frames(sec(doc["global_start_time"])) == START, "OTIO start")
    clips, paths, count, joins = [], set(), {"Video": 0, "Audio": 0}, []
    for t in doc["tracks"]["children"]:
        count[t["kind"]] += 1
        at = F(0)
        for c in t["children"]:
            if c["OTIO_SCHEMA"] == "Transition.1":
                joins.append((frames(at - sec(c["in_offset"])), frames(at + sec(c["out_offset"]))))
                continue
            r = c["source_range"]
            if c["OTIO_SCHEMA"] == "Clip.2":
                speed = next((e["time_scalar"] for e in c["effects"]), 1)
                clips.append((c["name"], (f"{t['kind'][0]}{count[t['kind']]}", frames(at), frames(sec(r["duration"])), frames(sec(r["start_time"])), speed)))
                paths.add(url_path(c["media_references"]["DEFAULT_MEDIA"]["target_url"]))
            at += sec(r["duration"])
    return clips, paths, joins


# ---- FCP7 XML: element lists from Apple's version 5 DTD ----
FCP7 = {
    "xmeml": "project sequence bin clip importoptions",
    "sequence": "name duration rate timecode in out marker media uuid",
    "media": "video audio",
    "video": "in out track format samplecharacteristics duration",
    "audio": "in out track format outputs channelcount samplecharacteristics duration",
    "format": "samplecharacteristics",
    "samplecharacteristics": "rate width height",
    "track": "clipitem transitionitem generatoritem enabled locked outputchannelindex",
    "clipitem": "name duration rate enabled in out start end file link marker filter sourcetrack",
    "transitionitem": "name rate start end alignment effect",
    "file": "name rate duration media timecode pathurl width height",
    "rate": "ntsc timebase",
    "timecode": "rate string frame source displayformat format reel field",
    "reel": "name",
    "marker": "name in out comment",
    "link": "mediatype trackindex clipindex groupindex linkclipref",
    "filter": "start end effect enabled",
    "effect": "name effectid effectcategory effecttype mediatype parameter",
    "parameter": "name parameterid value valuemin valuemax",
    "sourcetrack": "mediatype trackindex",
}


def cut_under(t):
    start, end = int(t.findtext("start")), int(t.findtext("end"))
    return {"start": start, "end": end, "center": (start + end) // 2}[t.findtext("alignment").removesuffix("-black")]


def fcp7(text):
    root = ET.fromstring(text)
    ids = [n.get("id") for n in root.iter() if n.get("id") and (n.tag != "file" or len(n))]
    ok(len(ids) == len(set(ids)), "FCP7 ids are unique")
    for n in root.iter():
        if len(n):
            extra = {k.tag for k in n} - set(FCP7[n.tag].split())
            ok(not extra, f"<{n.tag}> may not hold {extra}")
    seq = root.find("sequence")
    for r in root.iter("rate"):
        ok((r.findtext("timebase"), r.findtext("ntsc")) == ("30", "TRUE"), "FCP7 rate")
    ok(int(seq.findtext("timecode/frame")) == START and seq.findtext("timecode/string") == "01:00:00;00", "FCP7 start")
    files = {f.get("id"): f for f in root.iter("file") if len(f)}
    names = {c.get("id"): c.findtext("name") for c in root.iter("clipitem")}
    for l in root.iter("linkclipref"):
        ok(l.text in names, "links point to clips")
    clips, joins = [], []
    for kind in ("video", "audio"):
        for n, t in enumerate(seq.findall(f"media/{kind}/track"), 1):
            items = [i for i in t if i.tag.endswith("item")]
            for i, c in enumerate(items):
                num = lambda k: int(c.findtext(k))
                if c.tag == "transitionitem":
                    joins.append((num("start"), num("end")))
                    continue
                start, end, first, last = num("start"), num("end"), num("in"), num("out")
                middle = cut_under
                lead = 0
                if start == -1:
                    ok(items[i - 1].tag == "transitionitem", "start of -1 follows a transition")
                    cut = middle(items[i - 1])
                    lead = cut - int(items[i - 1].findtext("start"))
                    start = cut
                tail = 0
                if end == -1:
                    ok(items[i + 1].tag == "transitionitem", "end of -1 precedes a transition")
                    end = middle(items[i + 1])
                    tail = int(items[i + 1].findtext("end")) - end
                ok(last - first == end - start + lead + tail, "out - in covers the clip and its transitions")
                speed = F(next((p.findtext("value") for p in c.iter("parameter") if p.findtext("parameterid") == "speed"), "100")) / 100
                f = files[c.find("file").get("id")]
                clips.append((c.findtext("name"), (f"{kind[0].upper()}{n}", start, end - start, int(f.findtext("timecode/frame")) + int((first + lead) * speed), speed)))
    return clips, {url_path(f.findtext("pathurl")) for f in files.values()}, joins


# ---- FCPXML 1.10: child order and attributes from Apple's DTD, for the elements written ----
ANCHOR = "(?:(?:asset-clip|spine) )*"
MARKS = "(?:marker )*"
ORDER = {
    "fcpxml": "(?:resources )?library ",
    "resources": "(?:(?:asset|format) )*",
    "asset": "(?:media-rep )+",
    "library": "(?:event )*",
    "event": "(?:project )*",
    "project": "sequence ",
    "sequence": "spine ",
    "spine": "(?:(?:asset-clip|gap|transition) )*",
    "asset-clip": f"(?:timeMap )?{ANCHOR}{MARKS}",
    "gap": f"{ANCHOR}{MARKS}",
    "timeMap": "(?:timept )*",
}
ATTRS = {
    "fcpxml": ("version", ""),
    "format": ("id", "name frameDuration width height"),
    "asset": ("id", "name start duration hasVideo format hasAudio audioChannels"),
    "media-rep": ("src", "kind"),
    "event": ("", "name"),
    "project": ("", "name"),
    "sequence": ("format", "duration tcStart tcFormat"),
    "spine": ("", "lane offset name format"),
    "asset-clip": ("ref", "lane offset name start duration enabled srcEnable tcFormat"),
    "gap": ("duration", "name offset start enabled"),
    "transition": ("duration", "name offset"),
    "timept": ("time value", "interp"),
    "marker": ("start value", "duration note completed"),
}


def fcpxml(text):
    root = ET.fromstring(text)
    ok(root.get("version") == "1.10", "FCPXML version")
    ids = {n.get("id"): n for n in root.iter() if n.get("id")}

    def sec(v):
        m = re.fullmatch(r"(-?\d+)(?:/(\d+))?s", v)
        ok(m and int(m[2] or 1) < 2**32, f"time {v}")
        return F(int(m[1]), int(m[2] or 1))

    for n in root.iter():
        ok(re.fullmatch(ORDER.get(n.tag, ""), "".join(k.tag + " " for k in n)), f"<{n.tag}> children are out of order")
        need, may = ATTRS.get(n.tag, ("", ""))
        ok(set(need.split()) <= set(n.keys()) <= set(f"{need} {may}".split()), f"<{n.tag}> attributes {sorted(n.keys())}")
        for a in ("ref", "format"):
            ok(n.get(a) is None or n.get(a) in ids, f"{a} points to a resource")
        for a in ("offset", "duration"):
            if n.get(a) and n.tag in ("asset-clip", "gap", "transition"):
                frames(sec(n.get(a)))
    seq = next(root.iter("sequence"))
    ok(frames(sec(seq.get("tcStart"))) == START and seq.get("tcFormat") == "DF", "FCPXML start")
    clips, joins = [], []

    def walk(spine, base, zero, track):
        at = F(0)
        for k in spine:
            offset = sec(k.get("offset")) - zero
            length = sec(k.get("duration"))
            if k.tag == "transition":
                joins.append((frames(base + offset), frames(base + offset + length)))
                continue
            ok(offset == at, "storyline items follow one another")
            at += length
            clock = sec(k.get("start"))
            for s in k.findall("spine"):
                lane = int(s.get("lane"))
                walk(s, base + offset + sec(s.get("offset")) - clock, F(0), f"V{lane + 1}" if lane > 0 else f"A{-lane}")
            if k.tag == "gap":
                continue
            source, speed = clock, F(1)
            points = [(sec(p.get("time")), sec(p.get("value"))) for p in k.iter("timept")]
            if points:
                (t0, v0), (t1, v1) = points
                speed = (v1 - v0) / (t1 - t0)
                source = v0 + (clock - t0) * speed
            clips.append((k.get("name"), (track, frames(base + offset), frames(length), frames(source), speed)))

    walk(seq.find("spine"), F(0), sec(seq.get("tcStart")), "V1")
    return clips, {url_path(m.get("src")) for m in root.iter("media-rep")}, joins


# ---- CMX3600: fixed columns ----
EVENT = re.compile(r"(\d{3,5})  (\S{1,8}) +(V|A2?) +(C|D +(\d{3})) +" + " ".join([r"(\d\d:\d\d:\d\d[:;]\d\d)"] * 4))


def edl(text):
    lines = text.split("\r\n")
    ok(lines[0].startswith("TITLE: ") and lines[1] == "FCM: DROP FRAME", "EDL header")

    def count(tc):
        h, m, s, f = map(int, re.split("[:;]", tc))
        ok(tc[8] == ";" and not (m % 10 and not s and f < 2), f"{tc} is real drop-frame timecode")
        minutes = h * 60 + m
        return (minutes * 60 + s) * 30 + f - 2 * (minutes - minutes // 10)

    clips, paths, joins, last = [], set(), [], 0
    for line in lines[3:]:
        if line[:3].isdigit():  # Past 999 the numbers grow, which the crate reports.
            m = EVENT.fullmatch(line)
            ok(m, f"EDL columns: {line}")
            ok(int(m[1]) in (last, last + 1), "EDL numbers run in order")
            last = int(m[1])
            a, b, c, d = (count(m[i]) for i in range(6, 10))
            if c == d:
                continue
            clips.append(["", ("V1" if m[3] == "V" else "A" + (m[3][1:] or "1"), c - START, d - c, a, F(b - a, d - c))])
            if m[5]:
                joins.append((c - START, c - START + int(m[5])))
        elif line.startswith("M2"):
            ok(re.fullmatch(r"M2   \S{1,8} +-?\d{3}\.\d +\d\d:\d\d:\d\d[:;]\d\d", line), f"M2 columns: {line}")
            ok(F(line.split()[2]) / 30 == clips[-1][1][4], "M2 speed matches the source length")
        elif " CLIP NAME: " in line:
            clips[-1][0] = line.split(": ", 1)[1]
        elif line.startswith("* SOURCE FILE: "):
            paths.add(line[15:].replace("\\", "/"))
    return [tuple(c) for c in clips], paths, joins


READ = {"otio": otio, "fcp7": fcp7, "fcpxml": fcpxml, "edl": edl}


def matrix(tmp):
    for source in ("cut.otio", "cut.xml", "cut.fcpxml"):
        for form, reader in READ.items():
            r = run(HERE / "fixtures" / source, tmp / f"{source}-{form}", format=form)
            text = pathlib.Path(r["output"]).read_bytes().decode("utf-8")
            clips, paths, joins = reader(text)
            video = {n: c for n, c in clips if c[0][0] == "V"}
            sound = {n: c for n, c in clips if c[0][0] == "A"}
            ok(video == (EDL if form == "edl" else PICTURE), f"{source} to {form}: {video}")
            want = SOUND
            if (source, form) == ("cut.fcpxml", "edl"):
                # Its sound fades with the picture, so the last 10 frames play under an edit to black.
                want = ("A1", 0, 90, 215834, 1)
                ok(sound[""][:3] == ("A1", 90, 10), f"{source} to {form}: {sound}")
            ok(sound["Opening"] == want, f"{source} to {form}: {sound}")
            ok((90, 110) in joins, f"{source} to {form}: dissolve {joins}")
            ok(paths == PATHS, f"{source} to {form}: {paths}")
            print(f"  {source:<11} to {form:<7} {len(clips)} clips, {len(joins)} transitions match")
    # An EDL already holds the shifted dissolve, so its picture must match the EDL table everywhere.
    for form, reader in READ.items():
        r = run(HERE / "fixtures/cut.edl", tmp / f"edl-{form}", format=form, rate=29.97)
        clips, _, _ = reader(pathlib.Path(r["output"]).read_bytes().decode("utf-8"))
        ok({n: c for n, c in clips if c[0][0] == "V"} == EDL, f"cut.edl to {form}: {clips}")
        print(f"  cut.edl     to {form:<7} {len(clips)} clips match")


def long(count):
    """A cut on two picture and two linked sound tracks, with dissolves and markers, and where every clip belongs."""
    fps = 30000 / 1001
    t = lambda v: {"OTIO_SCHEMA": "RationalTime.1", "rate": fps, "value": float(v)}
    span = lambda a, b: {"OTIO_SCHEMA": "TimeRange.1", "start_time": t(a), "duration": t(b)}
    tracks, table = [], []
    for name, kind in (("V1", "Video"), ("V2", "Video"), ("A1", "Audio"), ("A2", "Audio")):
        items, at = [], 0
        for i in range(count // 4):
            n, length, first = i % 500, 20 + i % 90, START + i % 500 * 9000 + 100 + i % 800
            path = f"file:///D:/Footage/Day%201/A{n:04}.mov"
            media = {"OTIO_SCHEMA": "ExternalReference.1", "name": f"A{n:04}.mov", "target_url": path, "available_range": span(START + n * 9000, 9000)}
            mark = [{"OTIO_SCHEMA": "Marker.2", "name": f"m{i}", "color": "RED", "marked_range": span(first + 3, 0)}] if i % 20 == 0 else []
            link = {"producer": {"link": i * 2 + int(name[1])}}
            items.append({"OTIO_SCHEMA": "Clip.2", "name": f"{name} {i}", "source_range": span(first, length), "markers": mark, "metadata": link, "media_references": {"DEFAULT_MEDIA": media}, "active_media_reference_key": "DEFAULT_MEDIA"})
            table.append((f"{name} {i}", (name, at, length, first, 1)))
            at += length
            if i % 10 == 5 and name == "V1":
                items.append({"OTIO_SCHEMA": "Transition.1", "name": "", "transition_type": "SMPTE_Dissolve", "in_offset": t(6), "out_offset": t(6)})
        tracks.append({"OTIO_SCHEMA": "Track.1", "kind": kind, "children": items})
    doc = {"OTIO_SCHEMA": "Timeline.1", "name": "Long", "global_start_time": t(START), "tracks": {"OTIO_SCHEMA": "Stack.1", "children": tracks}}
    return json.dumps(doc), table


def speed(tmp):
    for count in (5_000, 10_000):
        text, table = long(count)
        big = tmp / f"long{count}.otio"
        big.write_text(text, "utf-8")
        print(f"{count} clips on 4 linked tracks, 500 files, {count // 40} dissolves. Times include disk and the media check:")
        for form, reader in READ.items():
            there = run(big, tmp / f"{count}-{form}", format=form)
            back = run(there["output"], tmp / f"{count}-back-{form}", rate=29.97)
            data = pathlib.Path(there["output"]).read_bytes()
            clips, _, joins = reader(data.decode("utf-8"))
            if form == "edl":
                want = {}
                for name, (track, at, length, first, _) in table:
                    i = int(name.split()[1])
                    early, late = (6 * (track == "V1" and i % 10 == k) for k in (6, 5))
                    want[name] = (track, at - early, length + early - late, (first - early) % DAY, 1)
                want = {k: v for k, v in want.items() if v[0] != "V2"}
            else:
                want = dict(table)
            wrong = [(n, c, want.get(n)) for n, c in clips if want.get(n) != c]
            ok(len(clips) == len(want) and not wrong, f"{count} {form}: {len(clips)} of {len(want)} clips, {len(wrong)} wrong, such as {wrong[:3]}")
            ok(len(joins) == count // 40, f"{count} {form}: {len(joins)} dissolves")
            print(f"  otio to {form:<7} {there['ms']:>5} ms, {len(data) / 1e6:.1f} MB. Read back {back['ms']} ms. All {len(clips)} clips in place")
        # Clips connected to one long gap, the way some apps write tracks.
        t = lambda n: f"{n * 1001}/30000s"
        inner = "".join(f'<asset-clip ref="a" lane="{1 + i % 4}" offset="{t(i // 4 * 10)}" start="{t(i % 900)}" duration="{t(10)}" name="c{i}"/>' for i in range(count))
        flat = tmp / f"flat{count}.fcpxml"
        flat.write_text(f'<fcpxml version="1.10"><resources><format id="f" frameDuration="1001/30000s"/><asset id="a" start="0s" duration="{t(1000)}" hasVideo="1" hasAudio="1" format="f"><media-rep src="file:///D:/a.mov"/></asset></resources><project name="p"><sequence format="f"><spine><gap offset="0s" start="0s" duration="{t(count // 4 * 10)}">{inner}</gap></spine></sequence></project></fcpxml>', "utf-8")
        r = run(flat, tmp / f"flat-{count}")
        ok((r["timeline"]["clips"], r["timeline"]["video_tracks"]) == (count * 2, 4), "connected clips keep their lanes")
        print(f"  reading {count} connected clips: {r['ms']} ms")


with tempfile.TemporaryDirectory() as d:
    matrix(pathlib.Path(d))
    speed(pathlib.Path(d))
print(f"All {checks} checks passed")
