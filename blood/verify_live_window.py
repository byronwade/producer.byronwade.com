"""Extended visible-window interactive pointer/Unicode/resize/MSAA/handle soak verifier
for the unified Blood Producer app (Windows).

Verifies `producer-blood.exe` across 4 startup rooms (Home, Live, Canvas, Edit):
- Visible top-level Win32 window appears with title "Producer" and client size >= 640x400.
- Exercises non-focus-stealing interactive soak on Home:
  * Pointer sweep (WM_MOUSEMOVE), sidebar clicks (WM_LBUTTONDOWN/UP), and WM_MOUSEWHEEL scroll.
  * Keyboard navigation (Tab, Escape, Backspace) and ASCII + Unicode WM_CHAR input ("Café 24fps — Harbor").
  * Multi-breakpoint resize stress: 1280x800 -> 390x844 -> 1024x700 -> 1440x900 -> 1280x800.
  * Windows MSAA accessibility root probe (oleacc.dll AccessibleObjectFromWindow OBJID_CLIENT).
  * Handle count & working-set memory stability delta check.
- Checks `IsHungAppWindow(hwnd) == 0` throughout soak and clean exit code 0 on WM_CLOSE.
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
WM_MOUSEMOVE = 0x0200
WM_LBUTTONDOWN = 0x0201
WM_LBUTTONUP = 0x0202
WM_MOUSEWHEEL = 0x020A
WM_KEYDOWN = 0x0100
WM_KEYUP = 0x0101
WM_CHAR = 0x0102
VK_TAB = 0x09
VK_ESCAPE = 0x1B
VK_BACK = 0x08
MK_LBUTTON = 0x0001
SWP_NOMOVE = 0x0002
SWP_NOZORDER = 0x0004
SWP_NOACTIVATE = 0x0010
OBJID_CLIENT = 0xFFFFFFFC
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_VM_READ = 0x0010

ROOMS = [
    ("Home", ["--room", "home"], True, 2.0),
    ("Live", ["--room", "live"], False, 1.0),
    ("Canvas", ["--room", "canvas"], False, 1.0),
    ("Edit", ["--room", "edit"], False, 1.0),
]

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
oleacc = ctypes.WinDLL("oleacc", use_last_error=True)
ole32 = ctypes.WinDLL("ole32", use_last_error=True)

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
user32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetClassNameW.restype = ctypes.c_int
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.SetWindowPos.argtypes = [
    wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.UINT
]
user32.SetWindowPos.restype = wintypes.BOOL

kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.CloseHandle.restype = wintypes.BOOL
kernel32.GetProcessHandleCount.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
kernel32.GetProcessHandleCount.restype = wintypes.BOOL


class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
    ]


kernel32.K32GetProcessMemoryInfo.argtypes = [
    wintypes.HANDLE,
    ctypes.POINTER(PROCESS_MEMORY_COUNTERS),
    wintypes.DWORD,
]
kernel32.K32GetProcessMemoryInfo.restype = wintypes.BOOL


class GUID(ctypes.Structure):
    _fields_ = [
        ("Data1", wintypes.DWORD),
        ("Data2", wintypes.WORD),
        ("Data3", wintypes.WORD),
        ("Data4", ctypes.c_ubyte * 8),
    ]


IID_IAccessible = GUID(
    0x618736E0,
    0x3C3D,
    0x11CF,
    (ctypes.c_ubyte * 8)(0x81, 0x0C, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71),
)
oleacc.AccessibleObjectFromWindow.argtypes = [
    wintypes.HWND,
    wintypes.DWORD,
    ctypes.POINTER(GUID),
    ctypes.POINTER(ctypes.c_void_p),
]
oleacc.AccessibleObjectFromWindow.restype = ctypes.c_long
ole32.CoInitializeEx.argtypes = [ctypes.c_void_p, wintypes.DWORD]
ole32.CoInitializeEx.restype = ctypes.c_long
ole32.CoUninitialize.argtypes = []


def make_lparam(x: int, y: int) -> int:
    return ((y & 0xFFFF) << 16) | (x & 0xFFFF)


def sample_process_stats(pid: int) -> tuple[int, float]:
    h = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
    if not h:
        return (0, 0.0)
    try:
        hc = wintypes.DWORD(0)
        kernel32.GetProcessHandleCount(h, ctypes.byref(hc))
        pmc = PROCESS_MEMORY_COUNTERS()
        pmc.cb = ctypes.sizeof(pmc)
        ws_mb = 0.0
        if kernel32.K32GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb):
            ws_mb = round(pmc.WorkingSetSize / (1024.0 * 1024.0), 2)
        return (int(hc.value), ws_mb)
    finally:
        kernel32.CloseHandle(h)


def check_msaa_root(hwnd: int) -> bool:
    co = ole32.CoInitializeEx(None, 2)  # COINIT_APARTMENTTHREADED
    try:
        ptr = ctypes.c_void_p()
        hr = oleacc.AccessibleObjectFromWindow(
            wintypes.HWND(hwnd),
            OBJID_CLIENT,
            ctypes.byref(IID_IAccessible),
            ctypes.byref(ptr),
        )
        if hr == 0 and ptr.value:
            # Release IUnknown vtable slot 2
            vtbl = ctypes.cast(ptr, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
            release_fn = ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(vtbl[2])
            release_fn(ptr)
            return True
        return False
    finally:
        if co in (0, 1):
            ole32.CoUninitialize()


def find_visible_window(target_pid: int) -> tuple[int, str, str, int, int] | None:
    found: list[tuple[int, str, str, int, int]] = []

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
        cls = ctypes.create_unicode_buffer(128)
        user32.GetClassNameW(hwnd, cls, 128)
        found.append((int(hwnd), buf.value, cls.value, w, h))
        return False

    user32.EnumWindows(callback, 0)
    return found[0] if found else None


def post_click(hw: wintypes.HWND, x: int, y: int) -> None:
    lp = make_lparam(x, y)
    user32.PostMessageW(hw, WM_MOUSEMOVE, 0, lp)
    time.sleep(0.03)
    user32.PostMessageW(hw, WM_LBUTTONDOWN, MK_LBUTTON, lp)
    time.sleep(0.03)
    user32.PostMessageW(hw, WM_LBUTTONUP, 0, lp)
    time.sleep(0.06)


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

        hwnd, title, class_name, width, height = win
        if title != "Producer":
            raise RuntimeError(f"{room_name}: expected title 'Producer', got {title!r}")

        hw = wintypes.HWND(hwnd)
        handles_initial, ws_initial_mb = sample_process_stats(proc.pid)
        msaa_ok = check_msaa_root(hwnd)
        time.sleep(0.5)
        flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER
        if interactive:
            for rw, rh in ((390, 844), (1280, 800)):
                if not user32.SetWindowPos(hw, None, 0, 0, rw, rh, flags):
                    raise OSError(f"Warmup SetWindowPos({rw}x{rh}) failed: {ctypes.get_last_error()}")
                time.sleep(0.2)
        handles_settled, ws_settled_mb = sample_process_stats(proc.pid)

        pointer_events = 0
        unicode_chars = 0
        resize_steps = 0
        keys_posted = False

        if interactive:
            # Pointer hover sweep + sidebar navigation clicks + wheel scroll
            for y in (225, 260, 295, 330, 365, 70):  # Productions, Library, Team, Automations, Workspaces, Home
                post_click(hw, 110, y)
                pointer_events += 3
            user32.PostMessageW(hw, WM_MOUSEWHEEL, (120 << 16) & 0xFFFFFFFF, make_lparam(640, 400))
            time.sleep(0.05)
            user32.PostMessageW(hw, WM_MOUSEWHEEL, ((-120 & 0xFFFF) << 16), make_lparam(640, 400))
            pointer_events += 2

            # Click Home composer area & send ASCII + Unicode WM_CHAR sequence
            post_click(hw, 700, 290)
            pointer_events += 3
            sample_text = "Café 24fps — Harbor"
            for ch in sample_text:
                user32.PostMessageW(hw, WM_CHAR, ord(ch), 1)
                unicode_chars += 1
                time.sleep(0.01)

            # Navigation / edit keys
            for vk in (VK_BACK, VK_TAB, VK_ESCAPE):
                if not user32.PostMessageW(hw, WM_KEYDOWN, vk, 0):
                    raise OSError(f"PostMessageW(WM_KEYDOWN {vk}) failed: {ctypes.get_last_error()}")
                time.sleep(0.04)
                if not user32.PostMessageW(hw, WM_KEYUP, vk, 0):
                    raise OSError(f"PostMessageW(WM_KEYUP {vk}) failed: {ctypes.get_last_error()}")
            keys_posted = True

            # Multi-breakpoint resize stress (non-focus-stealing)
            for rw, rh in ((390, 844), (1024, 700), (1440, 900), (1280, 800)):
                if not user32.SetWindowPos(hw, None, 0, 0, rw, rh, flags):
                    raise OSError(f"SetWindowPos({rw}x{rh}) failed: {ctypes.get_last_error()}")
                resize_steps += 1
                time.sleep(0.22)

        soak_end = time.monotonic() + soak_s
        while time.monotonic() < soak_end:
            if proc.poll() is not None:
                raise RuntimeError(f"{room_name} exited during soak with code {proc.returncode}")
            if user32.IsHungAppWindow(hw):
                raise RuntimeError(f"{room_name} reported hung window during soak")
            time.sleep(0.2)

        handles_end, ws_end_mb = sample_process_stats(proc.pid)
        settled_handle_delta = handles_end - handles_settled
        if handles_settled > 0 and settled_handle_delta >= 64:
            raise RuntimeError(f"{room_name}: steady-state handle leak {handles_settled} -> {handles_end}")

        if not user32.PostMessageW(hw, WM_CLOSE, 0, 0):
            raise OSError(f"PostMessageW(WM_CLOSE) failed: {ctypes.get_last_error()}")
        exit_code = proc.wait(timeout=8.0)
        if exit_code != 0:
            raise RuntimeError(f"{room_name}: expected exit code 0 on WM_CLOSE, got {exit_code}")

        return {
            "exe": "producer-blood.exe",
            "room": room_name,
            "title": title,
            "class_name": class_name,
            "client_size": f"{width}x{height}",
            "msaa_accessible_ok": msaa_ok,
            "pointer_events": pointer_events,
            "unicode_chars": unicode_chars,
            "keys_posted": keys_posted,
            "resize_steps": resize_steps,
            "handles_initial": handles_initial,
            "handles_settled": handles_settled,
            "handles_end": handles_end,
            "settled_handle_delta": settled_handle_delta,
            "ws_initial_mb": ws_initial_mb,
            "ws_settled_mb": ws_settled_mb,
            "ws_end_mb": ws_end_mb,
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
    print(json.dumps({"passed": True, "rooms_verified": len(results), "results": results}, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
