"""Bounded visible-window lifecycle smoke verifier for Blood Producer (Windows).

Launches `blood/producer-blood.exe` in an isolated temporary state directory,
verifies a visible top-level Win32 window appears at >= 640x400 client size,
stays alive across a 1.5s frame-loop soak, and exits cleanly with code 0 on WM_CLOSE.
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
APP_EXE = HERE / "producer-blood.exe"
WM_CLOSE = 0x0010

user32 = ctypes.WinDLL("user32", use_last_error=True)
EnumWindowsProc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

user32.EnumWindows.argtypes = [EnumWindowsProc, wintypes.LPARAM]
user32.EnumWindows.restype = wintypes.BOOL
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user32.GetWindowThreadProcessId.restype = wintypes.DWORD
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindowVisible.restype = wintypes.BOOL
user32.GetClientRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
user32.GetClientRect.restype = wintypes.BOOL
user32.GetWindowTextLengthW.argtypes = [wintypes.HWND]
user32.GetWindowTextLengthW.restype = ctypes.c_int
user32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetWindowTextW.restype = ctypes.c_int
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL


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


def main() -> int:
    if not APP_EXE.is_file():
        print(json.dumps({"passed": False, "error": f"Missing executable: {APP_EXE}"}))
        return 1

    with tempfile.TemporaryDirectory(prefix="producer-blood-win-") as raw_td:
        cmd = [
            str(APP_EXE),
            "--mock-tooling",
            "--state-dir", raw_td,
            "--width", "1280",
            "--height", "800",
        ]
        proc = subprocess.Popen(cmd, cwd=str(HERE))
        try:
            deadline = time.monotonic() + 8.0
            win = None
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError(f"producer-blood.exe exited early with code {proc.returncode}")
                win = find_visible_window(proc.pid)
                if win is not None:
                    break
                time.sleep(0.1)
            if win is None:
                raise TimeoutError("No visible top-level window >= 640x400 appeared within 8.0s")

            hwnd, title, width, height = win
            time.sleep(1.5)
            if proc.poll() is not None:
                raise RuntimeError(f"producer-blood.exe exited during 1.5s soak with code {proc.returncode}")

            if not user32.PostMessageW(wintypes.HWND(hwnd), WM_CLOSE, 0, 0):
                err = ctypes.get_last_error()
                raise OSError(f"PostMessageW(WM_CLOSE) failed with Win32 error {err}")

            exit_code = proc.wait(timeout=8.0)
            if exit_code != 0:
                raise RuntimeError(f"Expected exit code 0 on WM_CLOSE, got {exit_code}")

            print(json.dumps({
                "passed": True,
                "title": title,
                "client_size": f"{width}x{height}",
                "exit_code": exit_code,
            }))
            return 0
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=3.0)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=3.0)


if __name__ == "__main__":
    sys.exit(main())
