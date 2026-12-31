#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>

typedef uint32_t (*obs_get_version_fn)(void);
typedef const char *(*obs_get_version_string_fn)(void);
typedef bool (*obs_initialized_fn)(void);

static const char *const kCheckedSymbols[24] = {
    "obs_startup",
    "obs_shutdown",
    "obs_scene_create",
    "obs_scene_add",
    "obs_source_create",
    "obs_source_release",
    "obs_video_encoder_create",
    "obs_audio_encoder_create",
    "obs_output_create",
    "obs_output_start",
    "obs_output_stop",
    "obs_set_output_source",
    "obs_data_create_from_json",
    "obs_data_release",
    "obs_output_get_signal_handler",
    "obs_add_raw_video_callback",
    "obs_remove_raw_video_callback",
    "obs_source_properties",
    "obs_source_get_width",
    "obs_source_get_height",
    "signal_handler_connect",
    "video_output_connect",
    "obs_get_video_frame_time",
    "obs_wait_for_destroy_queue",
};

static size_t copy_cstr(uint8_t *dst, size_t dst_cap, const char *src) {
    if (!dst || dst_cap == 0 || !src) return 0;
    size_t n = strlen(src);
    if (n > dst_cap) n = dst_cap;
    memcpy(dst, src, n);
    return n;
}

static size_t append_missing(uint8_t *dst, size_t dst_cap, size_t cur, const char *sym) {
    if (!dst || dst_cap == 0 || !sym) return cur;
    if (cur > 0 && cur < dst_cap) {
        dst[cur++] = (uint8_t)',';
    }
    size_t n = strlen(sym);
    if (cur + n > dst_cap) {
        n = dst_cap - cur;
    }
    if (n > 0) {
        memcpy(dst + cur, sym, n);
        cur += n;
    }
    return cur;
}

// Read-only OBS 33.0.3 runtime probe: loads obs.dll with AddDllDirectory,
// checks version/initialized and 24 core symbols, then unloads cleanly.
// Never calls obs_startup or obs_shutdown.
// Returns: 1 = loaded & probed, 0 = missing/unloadable DLL or invalid path.
int32_t producer_obs_probe(
    const uint8_t *path_ptr,
    size_t path_len,
    uint32_t *out_version,
    int32_t *out_initialized,
    uint32_t *out_resolved,
    uint32_t *out_total,
    uint8_t *ver_buf,
    size_t ver_cap,
    uint32_t *out_ver_len,
    uint8_t *miss_buf,
    size_t miss_cap,
    uint32_t *out_miss_len
) {
    if (out_version) *out_version = 0;
    if (out_initialized) *out_initialized = 0;
    if (out_resolved) *out_resolved = 0;
    if (out_total) *out_total = 24;
    if (out_ver_len) *out_ver_len = 0;
    if (out_miss_len) *out_miss_len = 0;

    if (!path_ptr || path_len == 0 || path_len > 2048) {
        return 0;
    }

    char utf8_path[2049];
    memcpy(utf8_path, path_ptr, path_len);
    utf8_path[path_len] = '\0';

    wchar_t wpath[2049];
    int wlen = MultiByteToWideChar(CP_UTF8, 0, utf8_path, -1, wpath, 2048);
    if (wlen <= 0) {
        return 0;
    }

    wchar_t wdir[2049];
    wcsncpy(wdir, wpath, 2048);
    wdir[2048] = L'\0';
    wchar_t *last_sep = wcsrchr(wdir, L'\\');
    wchar_t *last_fwd = wcsrchr(wdir, L'/');
    if (last_fwd && (!last_sep || last_fwd > last_sep)) {
        last_sep = last_fwd;
    }
    DLL_DIRECTORY_COOKIE cookie = NULL;
    if (last_sep) {
        *last_sep = L'\0';
        cookie = AddDllDirectory(wdir);
    }

    HMODULE mod = LoadLibraryExW(wpath, NULL, 0x00000100u | 0x00001000u);
    if (!mod) {
        if (cookie) RemoveDllDirectory(cookie);
        return 0;
    }

    obs_get_version_fn fn_ver = (obs_get_version_fn)GetProcAddress(mod, "obs_get_version");
    obs_get_version_string_fn fn_ver_str = (obs_get_version_string_fn)GetProcAddress(mod, "obs_get_version_string");
    obs_initialized_fn fn_init = (obs_initialized_fn)GetProcAddress(mod, "obs_initialized");

    if (fn_ver && out_version) {
        *out_version = fn_ver();
    }
    if (fn_ver_str && ver_buf && out_ver_len) {
        const char *vs = fn_ver_str();
        if (vs) {
            *out_ver_len = (uint32_t)copy_cstr(ver_buf, ver_cap, vs);
        }
    }
    if (fn_init && out_initialized) {
        *out_initialized = fn_init() ? 1 : 0;
    }

    uint32_t resolved = 0;
    size_t miss_len = 0;
    for (size_t i = 0; i < 24; i++) {
        FARPROC sym = GetProcAddress(mod, kCheckedSymbols[i]);
        if (sym != NULL) {
            resolved++;
        } else {
            miss_len = append_missing(miss_buf, miss_cap, miss_len, kCheckedSymbols[i]);
        }
    }
    if (out_resolved) *out_resolved = resolved;
    if (out_miss_len) *out_miss_len = (uint32_t)miss_len;

    FreeLibrary(mod);
    if (cookie) RemoveDllDirectory(cookie);
    return 1;
}
