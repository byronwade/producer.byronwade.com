"""Bounded visible-window interactive soak verifier for the unified Blood Producer app (Windows).

Verifies `producer-blood.exe` across 4 startup rooms (Home, Live, Canvas, Edit):
- Visible top-level Win32 window appears with title "Producer" and client size >= 640x400.
- Exercises interactive WM_KEYDOWN/WM_KEYUP (Tab, Escape) and non-focus-stealing SetWindowPos
  resize (1280x800 -> 1024x700 -> 1280x800) on the Home launch.
- Checks `IsHungAppWindow(hwnd) == 0` and live process stability during the soak.
- Sends WM_CLOSE and confirms clean exit code 0 within 8.0s.
"""
from __future__ import annotations

import ctypes
from ctypes import wintypes
import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent

WM_CLOSE = 0x0010
WM_KEYDOWN = 0x0100
WM_KEYUP = 0x0101
VK_TAB = 0x09
VK_ESCAPE = 0x1B
SWP_NOMOVE = 0x0002
SWP_NOZORDER = 0x0004
SWP_NOACTIVATE = 0x0010

ROOMS = [
    ("Home", ["--room", "home"], True, 2.0),
    ("Live", ["--room", "live"], False, 1.0),
    ("Canvas", ["--room", "canvas"], False, 1.0),
    ("Edit", ["--room", "edit"], False, 1.0),
]

user32 = ctypes.WinDLL("user32", use_last_error=True)
EnumWindowsProc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

user32.EnumWindows.argtypes = [EnumWindowsProc, wintypes.LPARAM]
user32.EnumWindows.restype = wintypes.BOOL
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user32.GetWindowThreadProcessId.restype = wintypes.DWORD
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindowVisible.restype = wintypes.BOOL
user32.IsHungAppWindow.argtypes = [wintypes.HWND]
user32.IsHungAppWindow.restype = wintypes.BOOL
user32.GetClientRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
user32.GetClientRect.restype = wintypes.BOOL
user32.GetWindowTextLengthW.argtypes = [wintypes.HWND]
user32.GetWindowTextLengthW.restype = ctypes.c_int
user32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetWindowTextW.restype = ctypes.c_int
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.SetWindowPos.argtypes = [
    wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.UINT
]
user32.SetWindowPos.restype = wintypes.BOOL


def find_visible_window(target_pid: int) -> tuple[int, str, int, int] | None:
    found: list[tuple[int, str, int, int]] = []

    @EnumWindowsProc
    def callback(hwnd, _lparam):
        pid = wintypes.DWORD(0)
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        if pid.value != target_pid or not user32.IsWindowVisible(hwnd):
            return True
        rect = wintypes.RECT()
        if not user32.GetClientRect(hwnd, ctypes.byref(rect)):
            return True
        w = int(rect.right - rect.left)
        h = int(rect.bottom - rect.top)
        if w < 640 or h < 400:
            return True
        length = user32.GetWindowTextLengthW(hwnd)
        buf = ctypes.create_unicode_buffer(length + 1)
        user32.GetWindowTextW(hwnd, buf, length + 1)
        found.append((int(hwnd), buf.value, w, h))
        return False

    user32.EnumWindows(callback, 0)
    return found[0] if found else None


def verify_room(room_name: str, extra_args: list[str], interactive: bool, soak_s: float, state_dir: Path) -> dict:
    exe = HERE / "producer-blood.exe"
    if not exe.is_file():
        raise FileNotFoundError(f"Missing executable: {exe}")
    state_dir.mkdir(parents=True, exist_ok=True)
    cmd = [
        str(exe),
        *extra_args,
        "--mock-tooling",
        "--state-dir", str(state_dir),
        "--width", "1280",
        "--height", "800",
    ]
    proc = subprocess.Popen(cmd, cwd=str(HERE))
    try:
        deadline = time.monotonic() + 8.0
        win = None
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                raise RuntimeError(f"{room_name} exited early with code {proc.returncode}")
            win = find_visible_window(proc.pid)
            if win is not None:
                break
            time.sleep(0.1)
        if win is None:
            raise TimeoutError(f"{room_name}: no visible top-level window >= 640x400 within 8.0s")

        hwnd, title, width, height = win
        if title != "Producer":
            raise RuntimeError(f"{room_name}: expected title 'Producer', got {title!r}")

        resized = False
        keys_posted = False
        if interactive:
            hw = wintypes.HWND(hwnd)
            for vk in (VK_TAB, VK_ESCAPE):
                if not user32.PostMessageW(hw, WM_KEYDOWN, vk, 0):
                    raise OSError(f"PostMessageW(WM_KEYDOWN {vk}) failed: {ctypes.get_last_error()}")
                time.sleep(0.05)
                if not user32.PostMessageW(hw, WM_KEYUP, vk, 0):
                    raise OSError(f"PostMessageW(WM_KEYUP {vk}) failed: {ctypes.get_last_error()}")
            keys_posted = True

            flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER
            if not user32.SetWindowPos(hw, None, 0, 0, 1024, 700, flags):
                raise OSError(f"SetWindowPos(1024x700) failed: {ctypes.get_last_error()}")
            time.sleep(0.25)
            if not user32.SetWindowPos(hw, None, 0, 0, 1280, 800, flags):
                raise OSError(f"SetWindowPos(1280x800) failed: {ctypes.get_last_error()}")
            resized = True

        soak_end = time.monotonic() + soak_s
        while time.monotonic() < soak_end:
            if proc.poll() is not None:
                raise RuntimeError(f"{room_name} exited during soak with code {proc.returncode}")
            if user32.IsHungAppWindow(wintypes.HWND(hwnd)):
                raise RuntimeError(f"{room_name} reported hung window during soak")
            time.sleep(0.2)

        if not user32.PostMessageW(wintypes.HWND(hwnd), WM_CLOSE, 0, 0):
            raise OSError(f"PostMessageW(WM_CLOSE) failed: {ctypes.get_last_error()}")
        exit_code = proc.wait(timeout=8.0)
        if exit_code != 0:
            raise RuntimeError(f"{room_name}: expected exit code 0 on WM_CLOSE, got {exit_code}")

        return {
            "exe": "producer-blood.exe",
            "room": room_name,
            "title": title,
            "client_size": f"{width}x{height}",
            "keys_posted": keys_posted,
            "resized": resized,
            "hung": False,
            "exit_code": exit_code,
        }
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=3.0)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=3.0)


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory(prefix="producer-blood-win-") as raw_td:
        root = Path(raw_td)
        for room_name, extra_args, interactive, soak_s in ROOMS:
            res = verify_room(room_name, extra_args, interactive, soak_s, root / room_name.lower())
            results.append(res)
    print(json.dumps({"passed": True, "rooms_verified": len(results), "results": results}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
