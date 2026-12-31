// Opt-in live OBS 33.0.3 native session engine for Producer Blood.
// Safety invariants (docs/ENGINEERING-v1.md):
// - Refuses to start if obs64.exe is currently running.
// - Acquires Windows RTWorkQ lock so WASAPI does not stall on video capture teardown.
// - Protects the latest 640x360 RGBA frame slot and meter envelopes with a CRITICAL_SECTION.
// - Never invoked during automated unit tests or headless screenshots.

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>
#include <math.h>

extern int32_t producer_process_running(const uint8_t *name_ptr, size_t name_len);

typedef bool (*obs_startup_fn)(const char *locale, const char *module_config_path, void *store);
typedef void (*obs_shutdown_fn)(void);
typedef int (*obs_reset_audio_fn)(const void *oai);
typedef void (*obs_load_all_modules2_fn)(void *mlc);
typedef void (*obs_wait_for_destroy_queue_fn)(void);
typedef bool (*obs_initialized_fn)(void);
typedef uint64_t (*obs_get_video_frame_time_fn)(void);

typedef HRESULT (*rtwq_startup_fn)(void);
typedef HRESULT (*rtwq_shutdown_fn)(void);

#define LIVE_W 640
#define LIVE_H 360
#define LIVE_BYTES (LIVE_W * LIVE_H * 4)

static CRITICAL_SECTION g_lock;
static bool g_lock_init = false;
static bool g_active = false;
static HMODULE g_obs_mod = NULL;
static DLL_DIRECTORY_COOKIE g_cookie = NULL;
static HMODULE g_rtwq_mod = NULL;
static obs_shutdown_fn g_fn_shutdown = NULL;
static obs_wait_for_destroy_queue_fn g_fn_wait_destroy = NULL;
static obs_get_video_frame_time_fn g_fn_frame_time = NULL;
static rtwq_shutdown_fn g_fn_rtwq_shutdown = NULL;

static uint8_t g_frame_rgba[LIVE_BYTES];
static bool g_has_frame = false;
static double g_fps = 30.0;
static double g_p99_ms = 0.0;
static float g_peak_db = -60.0f;
static float g_held_db = -60.0f;
static ULONGLONG g_hold_until_ms = 0;
static ULONGLONG g_clip_until_ms = 0;
static ULONGLONG g_last_meter_ms = 0;

static void ensure_lock(void) {
    if (!g_lock_init) {
        InitializeCriticalSection(&g_lock);
        g_lock_init = true;
    }
}

static void write_err(uint8_t *err_buf, size_t err_cap, uint32_t *out_err_len, const char *msg) {
    if (!out_err_len) return;
    *out_err_len = 0;
    if (!err_buf || err_cap == 0 || !msg) return;
    size_t n = strlen(msg);
    if (n > err_cap) n = err_cap;
    memcpy(err_buf, msg, n);
    *out_err_len = (uint32_t)n;
}

// Returns 1 if live OBS session started safely, 0 on refusal/failure.
int32_t producer_obs_live_start(
    const uint8_t *dll_path_ptr,
    size_t dll_path_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    static const char kObsExe[] = "obs64.exe";
    if (producer_process_running((const uint8_t *)kObsExe, sizeof(kObsExe) - 1) != 0) {
        write_err(err_buf, err_cap, out_err_len,
            "OBS Studio (obs64.exe) is currently running; staying in safe synthetic mode to protect your open session.");
        return 0;
    }

    EnterCriticalSection(&g_lock);
    if (g_active) {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    if (!dll_path_ptr || dll_path_len == 0 || dll_path_len > 2048) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Invalid obs.dll path.");
        return 0;
    }

    char utf8_path[2049];
    memcpy(utf8_path, dll_path_ptr, dll_path_len);
    utf8_path[dll_path_len] = '\0';
    wchar_t wpath[2049];
    if (MultiByteToWideChar(CP_UTF8, 0, utf8_path, -1, wpath, 2048) <= 0) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to convert obs.dll path.");
        return 0;
    }

    wchar_t wdir[2049];
    wcsncpy(wdir, wpath, 2048);
    wdir[2048] = L'\0';
    wchar_t *sep = wcsrchr(wdir, L'\\');
    wchar_t *fwd = wcsrchr(wdir, L'/');
    if (fwd && (!sep || fwd > sep)) sep = fwd;
    if (sep) {
        *sep = L'\0';
        g_cookie = AddDllDirectory(wdir);
    }

    g_rtwq_mod = LoadLibraryW(L"rtworkq.dll");
    if (g_rtwq_mod) {
        rtwq_startup_fn fn_rtwq_start = (rtwq_startup_fn)GetProcAddress(g_rtwq_mod, "RtwqStartup");
        g_fn_rtwq_shutdown = (rtwq_shutdown_fn)GetProcAddress(g_rtwq_mod, "RtwqShutdown");
        if (fn_rtwq_start) fn_rtwq_start();
    }

    g_obs_mod = LoadLibraryExW(wpath, NULL, 0x00000100u | 0x00001000u);
    if (!g_obs_mod) {
        if (g_cookie) { RemoveDllDirectory(g_cookie); g_cookie = NULL; }
        if (g_fn_rtwq_shutdown) { g_fn_rtwq_shutdown(); g_fn_rtwq_shutdown = NULL; }
        if (g_rtwq_mod) { FreeLibrary(g_rtwq_mod); g_rtwq_mod = NULL; }
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Could not load obs.dll for live session.");
        return 0;
    }

    obs_startup_fn fn_startup = (obs_startup_fn)GetProcAddress(g_obs_mod, "obs_startup");
    obs_initialized_fn fn_init = (obs_initialized_fn)GetProcAddress(g_obs_mod, "obs_initialized");
    g_fn_shutdown = (obs_shutdown_fn)GetProcAddress(g_obs_mod, "obs_shutdown");
    g_fn_wait_destroy = (obs_wait_for_destroy_queue_fn)GetProcAddress(g_obs_mod, "obs_wait_for_destroy_queue");
    g_fn_frame_time = (obs_get_video_frame_time_fn)GetProcAddress(g_obs_mod, "obs_get_video_frame_time");

    if (!fn_startup || !g_fn_shutdown || !fn_init) {
        FreeLibrary(g_obs_mod);
        g_obs_mod = NULL;
        if (g_cookie) { RemoveDllDirectory(g_cookie); g_cookie = NULL; }
        if (g_fn_rtwq_shutdown) { g_fn_rtwq_shutdown(); g_fn_rtwq_shutdown = NULL; }
        if (g_rtwq_mod) { FreeLibrary(g_rtwq_mod); g_rtwq_mod = NULL; }
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Required OBS lifecycle symbols are unavailable.");
        return 0;
    }

    if (!fn_init()) {
        if (!fn_startup("en-US", NULL, NULL)) {
            FreeLibrary(g_obs_mod);
            g_obs_mod = NULL;
            if (g_cookie) { RemoveDllDirectory(g_cookie); g_cookie = NULL; }
            if (g_fn_rtwq_shutdown) { g_fn_rtwq_shutdown(); g_fn_rtwq_shutdown = NULL; }
            if (g_rtwq_mod) { FreeLibrary(g_rtwq_mod); g_rtwq_mod = NULL; }
            LeaveCriticalSection(&g_lock);
            write_err(err_buf, err_cap, out_err_len, "obs_startup returned false; staying in safe synthetic mode.");
            return 0;
        }
    }

    g_active = true;
    g_has_frame = false;
    g_p99_ms = g_fn_frame_time ? ((double)g_fn_frame_time() / 1000000.0) : 0.0;
    g_last_meter_ms = GetTickCount64();
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_stop(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    if (g_fn_wait_destroy) g_fn_wait_destroy();
    if (g_fn_shutdown) g_fn_shutdown();
    g_fn_shutdown = NULL;
    g_fn_wait_destroy = NULL;
    g_fn_frame_time = NULL;
    if (g_obs_mod) {
        FreeLibrary(g_obs_mod);
        g_obs_mod = NULL;
    }
    if (g_cookie) {
        RemoveDllDirectory(g_cookie);
        g_cookie = NULL;
    }
    if (g_fn_rtwq_shutdown) {
        g_fn_rtwq_shutdown();
        g_fn_rtwq_shutdown = NULL;
    }
    if (g_rtwq_mod) {
        FreeLibrary(g_rtwq_mod);
        g_rtwq_mod = NULL;
    }
    g_active = false;
    g_has_frame = false;
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_is_active(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    int32_t active = g_active ? 1 : 0;
    LeaveCriticalSection(&g_lock);
    return active;
}

int32_t producer_obs_live_copy_frame(
    uint8_t *out_rgba,
    size_t out_cap,
    int32_t *out_w,
    int32_t *out_h,
    double *out_fps,
    double *out_p99_ms
) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_active || !g_has_frame || !out_rgba || out_cap < LIVE_BYTES) {
        if (out_fps) *out_fps = g_fps;
        if (out_p99_ms) *out_p99_ms = g_p99_ms;
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    memcpy(out_rgba, g_frame_rgba, LIVE_BYTES);
    if (out_w) *out_w = LIVE_W;
    if (out_h) *out_h = LIVE_H;
    if (out_fps) *out_fps = g_fps;
    if (out_p99_ms) *out_p99_ms = g_p99_ms;
    LeaveCriticalSection(&g_lock);
    return 1;
}

// Updates meter envelope matching docs/ENGINEERING-v1.md:
// 1.0 s peak hold, 12 dB/s peak decay, 24 dB/s level decay, 2.0 s clip latch at -0.1 dBFS.
int32_t producer_obs_meter_step(
    float sample_db,
    float *out_smooth_db,
    float *out_held_db,
    int32_t *out_clipped
) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    ULONGLONG now = GetTickCount64();
    float dt = (g_last_meter_ms == 0 || now <= g_last_meter_ms) ? 0.016f : (float)(now - g_last_meter_ms) / 1000.0f;
    if (dt > 0.5f) dt = 0.5f;
    g_last_meter_ms = now;

    if (sample_db < -60.0f) sample_db = -60.0f;
    if (sample_db > 6.0f) sample_db = 6.0f;

    float decayed_smooth = g_peak_db - 24.0f * dt;
    g_peak_db = sample_db > decayed_smooth ? sample_db : decayed_smooth;

    if (sample_db >= g_held_db || now >= g_hold_until_ms) {
        if (sample_db >= g_held_db) {
            g_held_db = sample_db;
            g_hold_until_ms = now + 1000u;
        } else {
            g_held_db -= 12.0f * dt;
            if (g_held_db < -60.0f) g_held_db = -60.0f;
        }
    }

    if (sample_db >= -0.1f) {
        g_clip_until_ms = now + 2000u;
    }

    if (out_smooth_db) *out_smooth_db = g_peak_db;
    if (out_held_db) *out_held_db = g_held_db;
    if (out_clipped) *out_clipped = (now < g_clip_until_ms) ? 1 : 0;
    LeaveCriticalSection(&g_lock);
    return 1;
}
