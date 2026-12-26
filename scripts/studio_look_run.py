"""Start Blender safely: one render at a time on this PC, with a timeout and a card fallback.

  python studio_look_run.py [options] scene.py [-- arguments for the scene]
  python studio_look_run.py --cards

Everything Blender prints goes to a log file. Stdout carries one JSON result.
Exit codes: 0 finished, 1 the render failed, 2 bad request, 3 another render held the PC too long.

The scene script learns which card to use from STUDIO_DEVICE (OPTIX, HIP or CPU) and should call
studio_look.use_device() and studio_look.render_frames(). render_frames skips frames that are already
finished, so when a card fails the next one continues where it stopped.
"""
import argparse
import contextlib
import ctypes
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

WINDOWS = os.name == "nt"
BELOW_NORMAL = 0x4000
NO_WINDOW = 0x08000000
# The order for motion-blurred fur on the measured PC: RTX 3080, then RX 7900 XTX (15 to 25%
# slower at good and film, 50% at draft), then the processor, which took 217 seconds for one draft
# frame and so only suits drafts. EEVEE ignores this choice: Windows gives it the card that drives the main display.
ORDER = ("OPTIX", "HIP", "CPU")
NAMES = {"OPTIX": "NVIDIA card", "HIP": "AMD card", "CPU": "processor",
         "EEVEE": "quick preview renderer"}
# Wording Cycles and the drivers use when the card, not the scene, is at fault.
CARD_FAULT = re.compile(
    r"STUDIO_CARD_FAULT|out of (gpu )?memory|OPTIX_ERROR|CUDA error|CUDA_ERROR|HIP error|hipError|"
    r"Failed to create (CUDA|OptiX|HIP)|device (was )?(lost|removed)|DEVICE_LOST|Illegal address|"
    r"Launch (exceeded|failed)|Error loading .*kernel|Failed to (load|execute|build) .*kernel",
    re.I,
)


class RenderBusy(Exception):
    pass


def blender_path():
    found = os.environ.get("STUDIO_BLENDER")
    if found:
        return Path(found)
    root = Path(os.environ.get("ProgramFiles", "C:/Program Files")) / "Blender Foundation"
    return root / "Blender 5.2" / "blender.exe"


def lock_path():
    """One fixed place per person, so every copy of the project shares the same lock."""
    root = os.environ.get("LOCALAPPDATA")
    return (Path(root) / "Temp" if root else Path(tempfile.gettempdir())) / "producer-render.lock"


LOCK_BYTE = 1 << 20  # Past the owner note, so waiting programs can still read who holds it.


@contextlib.contextmanager
def render_lock(wait=1800, label="render", path=None):
    """Hold the only render slot. The system owns the lock, so it is freed even if we crash."""
    path = Path(path or lock_path())
    fd = os.open(path, os.O_RDWR | os.O_CREAT | getattr(os, "O_BINARY", 0))
    begun = time.monotonic()
    try:
        while not _try_lock(fd):
            if time.monotonic() - begun >= wait:
                raise RenderBusy(
                    f"Another render is still running{_owner(path)}. Try again when it finishes."
                )
            time.sleep(0.2)
        note = json.dumps({"pid": os.getpid(), "label": label, "since": time.strftime("%H:%M:%S")})
        os.lseek(fd, 0, os.SEEK_SET)
        os.write(fd, note.encode().ljust(400)[:400])
        try:
            yield time.monotonic() - begun
        finally:
            _unlock(fd)
    finally:
        os.close(fd)


def _try_lock(fd):
    os.lseek(fd, LOCK_BYTE, os.SEEK_SET)
    try:
        if WINDOWS:
            import msvcrt

            msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
        else:
            import fcntl

            fcntl.lockf(fd, fcntl.LOCK_EX | fcntl.LOCK_NB, 1, LOCK_BYTE)
        return True
    except OSError:
        return False


def _unlock(fd):
    os.lseek(fd, LOCK_BYTE, os.SEEK_SET)
    if WINDOWS:
        import msvcrt

        msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)
    else:
        import fcntl

        fcntl.lockf(fd, fcntl.LOCK_UN, 1, LOCK_BYTE)


def _owner(path):
    try:
        with open(path, "rb") as f:
            note = json.loads(f.read(400))
        return f" ({note['label']}, since {note['since']})"
    except (OSError, ValueError, KeyError):
        return ""


class Job:
    """A Windows job object: closing it, or dying while holding it, ends everything inside."""

    def __init__(self):
        self.handle = None
        if not WINDOWS:
            return
        k = self.k = ctypes.WinDLL("kernel32", use_last_error=True)
        k.CreateJobObjectW.restype = ctypes.c_void_p
        k.CreateJobObjectW.argtypes = [ctypes.c_void_p, ctypes.c_wchar_p]
        k.SetInformationJobObject.argtypes = [
            ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32]
        k.AssignProcessToJobObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        k.TerminateJobObject.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
        k.CloseHandle.argtypes = [ctypes.c_void_p]
        k.GetCurrentProcess.restype = ctypes.c_void_p

        class Limits(ctypes.Structure):
            _fields_ = [
                ("times", ctypes.c_int64 * 2), ("flags", ctypes.c_uint32),
                ("sets", ctypes.c_size_t * 2), ("active", ctypes.c_uint32),
                ("affinity", ctypes.c_size_t), ("priority", ctypes.c_uint32),
                ("scheduling", ctypes.c_uint32), ("io", ctypes.c_uint64 * 6),
                ("memory", ctypes.c_size_t * 4)]

        self.handle = k.CreateJobObjectW(None, None)
        limits = Limits()
        limits.flags = 0x2000  # KILL_ON_JOB_CLOSE
        if not self.handle or not k.SetInformationJobObject(
                self.handle, 9, ctypes.byref(limits), ctypes.sizeof(limits)):
            raise OSError(ctypes.get_last_error(), "Windows could not prepare the render safely.")

    def add(self, handle=None):
        if self.handle and not self.k.AssignProcessToJobObject(
                self.handle, handle if handle is not None else self.k.GetCurrentProcess()):
            raise OSError(ctypes.get_last_error(), "Windows could not contain the render.")

    def kill(self):
        if self.handle:
            self.k.TerminateJobObject(self.handle, 1)

    def close(self):
        if self.handle:
            self.k.CloseHandle(self.handle)
            self.handle = None


def nvidia_state(timeout=12):
    """'ready', 'missing' or 'stuck'. nvidia-smi can hang with a sick driver, so never wait for it."""
    try:
        p = subprocess.Popen(
            ["nvidia-smi", "--query-gpu=name,driver_version,memory.used,memory.total,temperature.gpu",
             "--format=csv,noheader,nounits"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, text=True,
            creationflags=NO_WINDOW if WINDOWS else 0)
    except OSError:
        return {"state": "missing"}
    try:
        text, _ = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        p.kill()  # Do not wait for it: a process stuck in the driver may never go away.
        return {"state": "stuck"}
    row = [x.strip() for x in (text.splitlines() or [""])[0].split(",")]
    if p.returncode or len(row) != 5:
        return {"state": "missing"}
    return {"state": "ready", "name": row[0], "driver": row[1], "used_mb": int(row[2]),
            "total_mb": int(row[3]), "celsius": int(row[4])}


def choose(device="auto"):
    """The devices to try, in order: the named one, then the other card, then the processor."""
    device = str(device).upper()
    if device == "AUTO":
        order = list(ORDER)
    elif device in ORDER:
        order = ["CPU"] if device == "CPU" else [device] + [x for x in ORDER if x != device]
    else:
        raise ValueError(f"Choose auto, {', '.join(x.lower() for x in ORDER)} for the card.")
    if "OPTIX" in order and nvidia_state()["state"] != "ready":
        order.remove("OPTIX")
    return order


def run(script, args=(), *, device="auto", fallback=True, timeout=900, stall=300, wait=1800,
        threads=8, expect=(), log=None, label=None, blend=None, gpu_backend=None, env=None):
    """Run one scene script in Blender and return a plain result dict. It never raises for a
    failed render; it does raise ValueError for a bad request and RenderBusy when the wait runs out.

    timeout  seconds for one whole attempt, all frames together, once this render owns the PC. The
             default suits a few frames: 24 film frames of fur need about 2400.
    stall    seconds without any new output before the device counts as stuck and the next one is
             tried. studio_look prints a line every ten seconds while a frame makes progress.
    expect   files that must exist, be new and be whole pictures for the render to count
    """
    script = Path(script).resolve()
    blender = blender_path()
    if not blender.is_file():
        raise ValueError("Blender 5.2 was not found. Install it, or set STUDIO_BLENDER to blender.exe.")
    if not script.is_file():
        raise ValueError(f"The scene script {script.name} was not found.")
    if not 1 <= threads <= 64 or timeout <= 0 or stall <= 0 or wait < 0:
        raise ValueError("Threads, timeout and wait must be sensible positive numbers.")
    order = choose(device)
    if not fallback:
        order = order[:1] if str(device).upper() in ("AUTO", order[0]) else []
        if not order:
            raise ValueError(f"The {NAMES[str(device).upper()]} is not available.")
    label = label or script.stem
    if log is None:
        handle, log = tempfile.mkstemp(prefix=f"{script.stem}-", suffix=".log")
        os.close(handle)
    log = Path(log)
    log.write_bytes(b"")
    command = [str(blender), "-b"]
    if blend:
        command.append(str(Path(blend).resolve()))
    command += ["--factory-startup", "-Y", "-t", str(threads)]
    if gpu_backend:
        command += ["--gpu-backend", gpu_backend]
    command += ["--python-exit-code", "1", "--python", str(script), "--", *map(str, args)]
    result = {"ok": False, "device": None, "tries": [], "frames": [], "log": str(log)}
    begun = time.time()
    env = {"STUDIO_RUN": uuid.uuid4().hex, **(env or {})}
    with render_lock(wait, label) as waited:
        result["waited"] = round(waited, 1)
        for kind in order:
            attempt = _attempt(command, kind, threads, timeout, stall, log, env, expect, begun)
            result["frames"] += attempt.pop("frames")
            text = attempt.pop("tail")
            result["tries"].append(attempt)
            if attempt["ok"]:
                result.update(ok=True, device=attempt.get("used") or kind)
                break
            result["details"] = text
            if not attempt["card_fault"]:
                break
    result["seconds"] = round(sum(x["seconds"] for x in result["tries"]), 1)
    result["message"] = _message(result)
    return result


def _attempt(command, kind, threads, timeout, stall, log, extra, expect, since):
    env = {**os.environ, "STUDIO_DEVICE": kind, "STUDIO_THREADS": str(threads),
           "OMP_NUM_THREADS": str(threads), "PYTHONUTF8": "1", "PYTHONUNBUFFERED": "1",
           "PYTHONDONTWRITEBYTECODE": "1", **extra}
    offset = log.stat().st_size
    job = Job()
    reason = None
    start = time.monotonic()
    try:
        with open(log, "ab") as out:
            p = subprocess.Popen(command, stdout=out, stderr=subprocess.STDOUT,
                                 stdin=subprocess.DEVNULL, env=env,
                                 creationflags=(BELOW_NORMAL | NO_WINDOW) if WINDOWS else 0)
        try:
            job.add(int(p._handle) if WINDOWS else None)
        except OSError:
            p.kill()
            raise
        size, moved = offset, start
        while p.poll() is None:
            time.sleep(0.1)
            now, length = time.monotonic(), log.stat().st_size
            if length != size:
                size, moved = length, now
            if now - start > timeout:
                reason = "timeout"
            elif now - moved > stall:
                reason = "stuck"
            if reason == "timeout" and now - moved > min(stall, timeout / 2, 60):
                reason = "stuck"  # Out of time while silent is a hang, not a slow scene.
            if reason:
                job.kill()
                p.kill()
                break
        with contextlib.suppress(subprocess.TimeoutExpired):
            p.wait(20)
    finally:
        job.kill()
        job.close()
    with open(log, "rb") as f:
        f.seek(offset)
        text = f.read().decode("utf-8", "replace")
    code = p.returncode
    frames, used = [], None
    for line in text.splitlines():
        for tag in ("STUDIO_FRAME ", "STUDIO_DEVICE "):
            if line.startswith(tag):
                with contextlib.suppress(ValueError):
                    value = json.loads(line[len(tag):])
                    if tag == "STUDIO_FRAME ":
                        frames.append(value)
                    else:
                        used = value.get("device")
    if frames:
        used = frames[-1].get("device", used)
    bad = [str(x) for x in expect if not whole(x, since)]
    if reason is None and code == 0 and bad:
        reason = "missing"
    elif reason is None and code != 0:
        # 1 is a Python error in the scene. Anything else is Blender itself going down.
        reason = "card" if CARD_FAULT.search(text) else "script" if code == 1 else "crash"
    return {
        "device": kind, "used": used, "ok": reason is None, "reason": reason, "exit": code,
        "seconds": round(time.monotonic() - start, 1), "missing": bad if reason == "missing" else [],
        # A slow scene is slow everywhere, so a plain timeout does not try the next, slower device.
        "card_fault": reason in ("card", "crash", "stuck") and kind != "CPU",
        "frames": frames, "tail": "\n".join(text.splitlines()[-25:]),
    }


def whole(path, since=0):
    """The file exists, is new, and is a complete picture or a non-empty file of another kind."""
    path = Path(path)
    try:
        if path.stat().st_size < 60 or path.stat().st_mtime < since - 2:
            return False
        with open(path, "rb") as f:
            head = f.read(8)
            f.seek(-12, os.SEEK_END)
            tail = f.read()
    except OSError:
        return False
    if path.suffix.lower() == ".png":
        return head == b"\x89PNG\r\n\x1a\n" and tail[4:8] == b"IEND"
    if path.suffix.lower() == ".exr":
        return head[:4] == b"\x76\x2f\x31\x01"
    return True


def _message(result):
    last = result["tries"][-1]
    name = NAMES.get(last["used"] if result["ok"] else None) or NAMES[last["device"]]
    if result["ok"]:
        failed = [NAMES[x["device"]] for x in result["tries"][:-1]]
        if failed:
            return f"Finished on the {name} after the {' and the '.join(failed)} failed."
        return f"Finished on the {name}."
    return {
        "timeout": "The render ran out of time. Try fewer frames, a smaller size or draft quality.",
        "stuck": f"The {name} stopped responding.",
        "card": f"The {name} could not finish the render.",
        "crash": "Blender closed unexpectedly while rendering.",
        "script": "The scene could not be built. The log has the details.",
        "missing": "Blender finished, but a picture is missing or incomplete.",
    }[last["reason"]]


def main(argv=None):
    p = argparse.ArgumentParser(description="Start Blender safely, one render at a time.")
    p.add_argument("--cards", action="store_true", help="show the cards without rendering")
    p.add_argument("--device", default="auto", help="auto, optix, hip or cpu")
    p.add_argument("--no-fallback", action="store_true")
    p.add_argument("--timeout", type=float, default=900)
    p.add_argument("--stall", type=float, default=300)
    p.add_argument("--wait", type=float, default=1800)
    p.add_argument("--threads", type=int, default=8)
    p.add_argument("--expect", action="append", default=[], help="a file that must be made")
    p.add_argument("--log")
    p.add_argument("--blend")
    p.add_argument("--gpu-backend", choices=("vulkan", "opengl"))
    p.add_argument("script", nargs="?")
    argv = list(sys.argv[1:] if argv is None else argv)
    cut = argv.index("--") if "--" in argv else len(argv)
    o = p.parse_args(argv[:cut])
    if o.cards:
        print(json.dumps({"nvidia": nvidia_state(), "order": choose("auto")}))
        return 0
    if not o.script:
        p.error("name a scene script")
    # Contain this program first: Blender is then born inside the job and can never outlive us.
    keeper = Job()
    keeper.add()
    try:
        result = run(o.script, argv[cut + 1:], device=o.device, fallback=not o.no_fallback,
                     timeout=o.timeout, stall=o.stall, wait=o.wait, threads=o.threads,
                     expect=o.expect, log=o.log, blend=o.blend, gpu_backend=o.gpu_backend)
    except RenderBusy as e:
        print(json.dumps({"ok": False, "message": str(e)}))
        return 3
    except ValueError as e:
        print(json.dumps({"ok": False, "message": str(e)}))
        return 2
    print(json.dumps(result), flush=True)
    return 0 if result["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
