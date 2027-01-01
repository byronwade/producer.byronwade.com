// Opt-in live OBS 33.0.3 native session engine for Producer Blood.
// Safety invariants (docs/ENGINEERING-v1.md):
// - Never invoked by producer_obs_probe (obs_probe.c stays 100% read-only with obs_initialized==false).
// - Refuses to start if obs64.exe is currently running.
// - Acquires Windows RTWorkQ lock so WASAPI does not stall on video capture teardown.
// - Raw video callback uses TryEnterCriticalSection only (never blocks OBS video thread).
// - Removes any temporary obs-ffmpeg-mux.exe copy on session stop.

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <math.h>

extern int32_t producer_process_running(const uint8_t *name_ptr, size_t name_len);

// Exact OBS 33.0.3 ABI structs matching vendor/libobs/obs.h, video-io.h, audio-io.h
struct obs_video_info_abi {
    const char *graphics_module;
    uint32_t fps_num;
    uint32_t fps_den;
    uint32_t base_width;
    uint32_t base_height;
    uint32_t output_width;
    uint32_t output_height;
    int32_t output_format;     // VIDEO_FORMAT_NV12 = 2
    uint32_t adapter;
    bool gpu_conversion;
    int32_t colorspace;        // VIDEO_CS_709 = 2
    int32_t range;             // VIDEO_RANGE_PARTIAL = 1
    int32_t scale_type;        // OBS_SCALE_BICUBIC = 2
};

struct obs_audio_info_abi {
    uint32_t samples_per_sec;
    int32_t speakers;          // SPEAKERS_STEREO = 2
};

struct obs_audio_info2_abi {
    uint32_t samples_per_sec;
    int32_t speakers;          // SPEAKERS_STEREO = 2
    uint32_t max_buffering_ms;
    bool fixed_buffering;
};

struct video_scale_info_abi {
    int32_t format;            // VIDEO_FORMAT_RGBA = 6
    uint32_t width;
    uint32_t height;
    int32_t range;             // VIDEO_RANGE_FULL = 2
    int32_t colorspace;        // VIDEO_CS_709 = 2
};

struct video_data_abi {
    uint8_t *data[8];
    uint32_t linesize[8];
    uint64_t timestamp;
};

typedef void (*raw_video_cb_t)(void *param, struct video_data_abi *frame);
typedef void (*signal_cb_t)(void *data, void *cd);

typedef bool (*obs_startup_fn)(const char *locale, const char *module_config_path, void *store);
typedef void (*obs_shutdown_fn)(void);
typedef bool (*obs_initialized_fn)(void);
typedef void (*obs_add_data_path_fn)(const char *path);
typedef void (*obs_add_module_path_fn)(const char *bin, const char *data);
typedef int (*obs_open_module_fn)(void **module, const char *path, const char *data_path);
typedef bool (*obs_init_module_fn)(void *module);
typedef void (*obs_post_load_modules_fn)(void);
typedef int (*obs_reset_video_fn)(struct obs_video_info_abi *ovi);
typedef void (*obs_set_video_levels_fn)(float sdr_white_level, float hdr_nominal_peak_level);
typedef bool (*obs_reset_audio_fn)(const struct obs_audio_info_abi *oai);
typedef bool (*obs_reset_audio2_fn)(const struct obs_audio_info2_abi *oai);
typedef void *(*obs_get_video_fn)(void);
typedef void *(*obs_get_audio_fn)(void);
typedef void *(*obs_scene_create_fn)(const char *name);
typedef void *(*obs_scene_get_source_fn)(const void *scene);
typedef void *(*obs_scene_add_fn)(void *scene, void *source);
typedef void (*obs_scene_release_fn)(void *scene);
typedef void *(*obs_source_create_fn)(const char *id, const char *name, void *settings, void *hotkey_data);
typedef void (*obs_source_update_fn)(void *source, void *settings);
typedef void (*obs_source_remove_fn)(void *source);
typedef void (*obs_source_release_fn)(void *source);
typedef void (*obs_set_output_source_fn)(uint32_t channel, void *source);
typedef void *(*obs_data_create_from_json_fn)(const char *json_string);
typedef void (*obs_data_release_fn)(void *data);
typedef void (*obs_add_raw_video_callback_fn)(const struct video_scale_info_abi *conv, raw_video_cb_t cb, void *param);
typedef void (*obs_remove_raw_video_callback_fn)(raw_video_cb_t cb, void *param);
typedef void *(*obs_output_create_fn)(const char *id, const char *name, void *settings, void *hotkey_data);
typedef bool (*obs_output_start_fn)(void *output);
typedef void (*obs_output_stop_fn)(void *output);
typedef void (*obs_output_force_stop_fn)(void *output);
typedef bool (*obs_output_active_fn)(const void *output);
typedef const char *(*obs_output_get_last_error_fn)(void *output);
typedef void (*obs_output_release_fn)(void *output);
typedef void (*obs_output_set_video_encoder_fn)(void *output, void *encoder);
typedef void (*obs_output_set_audio_encoder_fn)(void *output, void *encoder, size_t idx);
typedef void *(*obs_output_get_signal_handler_fn)(const void *output);
typedef void *(*obs_video_encoder_create_fn)(const char *id, const char *name, void *settings, void *hotkey_data);
typedef void *(*obs_audio_encoder_create_fn)(const char *id, const char *name, void *settings, size_t mixer_idx, void *hotkey_data);
typedef void (*obs_encoder_set_video_fn)(void *encoder, void *video);
typedef void (*obs_encoder_set_audio_fn)(void *encoder, void *audio);
typedef void (*obs_encoder_release_fn)(void *encoder);
typedef void (*signal_handler_connect_fn)(void *sh, const char *signal, signal_cb_t cb, void *data);
typedef void (*signal_handler_disconnect_fn)(void *sh, const char *signal, signal_cb_t cb, void *data);
typedef bool (*calldata_get_data_fn)(const void *data, const char *name, void *out, size_t size);
typedef bool (*obs_wait_for_destroy_queue_fn)(void);
typedef uint64_t (*obs_get_video_frame_time_fn)(void);
typedef bool (*obs_enum_encoder_types_fn)(size_t idx, const char **id);
typedef void *(*obs_get_source_properties_fn)(const char *id);
typedef void *(*obs_properties_get_fn)(void *props, const char *property);
typedef void (*obs_properties_destroy_fn)(void *props);
typedef size_t (*obs_property_list_item_count_fn)(void *p);
typedef const char *(*obs_property_list_item_name_fn)(void *p, size_t idx);
typedef const char *(*obs_property_list_item_string_fn)(void *p, size_t idx);
typedef void (*obs_source_set_muted_fn)(void *source, bool muted);
typedef void (*obs_source_set_volume_fn)(void *source, float volume);
typedef void (*obs_output_set_reconnect_settings_fn)(void *output, int retry_count, int retry_sec);
typedef void (*obs_volmeter_updated_fn)(void *param, const float magnitude[8], const float peak[8], const float input_peak[8]);
typedef void *(*obs_volmeter_create_fn)(int32_t fader_type);
typedef void (*obs_volmeter_destroy_fn)(void *volmeter);
typedef bool (*obs_volmeter_attach_source_fn)(void *volmeter, void *source);
typedef void (*obs_volmeter_detach_source_fn)(void *volmeter);
typedef void (*obs_volmeter_add_callback_fn)(void *volmeter, obs_volmeter_updated_fn cb, void *param);
typedef void (*obs_volmeter_remove_callback_fn)(void *volmeter, obs_volmeter_updated_fn cb, void *param);
typedef struct calldata_abi {
    uint8_t *stack;
    size_t size;
    size_t capacity;
    bool fixed;
} calldata_abi_t;

struct vec2_abi {
    float x;
    float y;
};
_Static_assert(sizeof(struct vec2_abi) == 8, "vec2 ABI size must match OBS 33");

struct obs_sceneitem_crop_abi {
    int32_t left;
    int32_t top;
    int32_t right;
    int32_t bottom;
};
_Static_assert(sizeof(struct obs_sceneitem_crop_abi) == 16, "obs_sceneitem_crop ABI size must match OBS 33");

#define OBS_SOURCE_FLAG_FORCE_MONO (1u << 1)
#define OBS_MONITORING_TYPE_NONE 0
#define OBS_MONITORING_TYPE_MONITOR_ONLY 1
#define OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT 2
#define OBS_TRANSITION_MODE_AUTO 0

typedef void (*obs_transition_set_fn)(void *transition, void *source);
typedef bool (*obs_transition_start_fn)(void *transition, int32_t mode, uint32_t duration_ms, void *dest);
typedef void *(*obs_transition_get_active_source_fn)(void *transition);
typedef void (*obs_source_filter_add_fn)(void *source, void *filter);
typedef void (*obs_source_filter_remove_fn)(void *source, void *filter);
typedef void *(*obs_source_get_filter_by_name_fn)(void *source, const char *name);
typedef void (*obs_source_set_enabled_fn)(void *source, bool enabled);
typedef uint32_t (*obs_source_get_flags_fn)(const void *source);
typedef void (*obs_source_set_flags_fn)(void *source, uint32_t flags);
typedef void (*obs_source_set_sync_offset_fn)(void *source, int64_t offset);
typedef void (*obs_source_set_monitoring_type_fn)(void *source, int32_t type);
typedef void (*obs_sceneitem_set_pos_fn)(void *item, const struct vec2_abi *pos);
typedef void (*obs_sceneitem_set_scale_fn)(void *item, const struct vec2_abi *scale);
typedef bool (*obs_sceneitem_set_visible_fn)(void *item, bool visible);
typedef void (*obs_sceneitem_set_crop_fn)(void *item, const struct obs_sceneitem_crop_abi *crop);
typedef void (*obs_sceneitem_set_order_position_fn)(void *item, int position);
typedef void (*obs_sceneitem_remove_fn)(void *item);
typedef bool (*obs_output_pause_fn)(void *output, bool pause);
typedef bool (*obs_output_paused_fn)(const void *output);
typedef bool (*obs_output_can_pause_fn)(const void *output);
typedef double (*obs_get_active_fps_fn)(void);
typedef uint64_t (*obs_get_average_frame_time_ns_fn)(void);
typedef uint32_t (*obs_get_lagged_frames_fn)(void);
typedef uint32_t (*obs_get_total_frames_fn)(void);
typedef void *(*os_cpu_usage_info_start_fn)(void);
typedef double (*os_cpu_usage_info_query_fn)(void *info);
typedef void (*os_cpu_usage_info_destroy_fn)(void *info);
typedef bool (*obs_enum_types_fn)(size_t idx, const char **id);

struct obs_service_resolution_abi {
    int cx;
    int cy;
};

struct obs_service_info_abi {
    const char *id;
    const char *(*get_name)(void *type_data);
    void *(*create)(void *settings, void *service);
    void (*destroy)(void *data);
    void (*activate)(void *data, void *settings);
    void (*deactivate)(void *data);
    void (*update)(void *data, void *settings);
    void (*get_defaults)(void *settings);
    void *(*get_properties)(void *data);
    bool (*initialize)(void *data, void *output);
    const char *(*get_url)(void *data);
    const char *(*get_key)(void *data);
    const char *(*get_username)(void *data);
    const char *(*get_password)(void *data);
    bool (*deprecated_1)(void);
    void (*apply_encoder_settings)(void *data, void *video_encoder_settings, void *audio_encoder_settings);
    void *type_data;
    void (*free_type_data)(void *type_data);
    const char *(*get_output_type)(void *data);
    void (*get_supported_resolutions)(void *data, struct obs_service_resolution_abi **resolutions, size_t *count);
    void (*get_max_fps)(void *data, int *fps);
    void (*get_max_bitrate)(void *data, int *video_bitrate, int *audio_bitrate);
    const char **(*get_supported_video_codecs)(void *data);
    const char *(*get_protocol)(void *data);
    const char **(*get_supported_audio_codecs)(void *data);
    const char *(*get_connect_info)(void *data, uint32_t type);
    bool (*can_try_to_connect)(void *data);
};

_Static_assert(sizeof(struct obs_service_info_abi) == 216, "obs_service_info ABI mismatch");

typedef void (*obs_register_service_s_fn)(const struct obs_service_info_abi *info, size_t size);
typedef bool (*obs_enum_service_types_fn)(size_t idx, const char **id);
typedef void *(*obs_service_create_fn)(const char *id, const char *name, void *settings, void *hotkey_data);
typedef void (*obs_service_release_fn)(void *service);
typedef void (*obs_output_set_service_fn)(void *output, void *service);
typedef uint64_t (*obs_output_get_total_bytes_fn)(const void *output);
typedef uint32_t (*obs_output_get_total_frames_fn)(const void *output);
typedef int (*obs_output_get_frames_dropped_fn)(const void *output);
typedef float (*obs_output_get_congestion_fn)(const void *output);
typedef void *(*obs_output_get_proc_handler_fn)(const void *output);
typedef bool (*proc_handler_call_fn)(void *handler, const char *name, calldata_abi_t *params);

typedef void (*obs_log_handler_fn)(int log_level, const char *msg, va_list args, void *param);
typedef void (*base_get_log_handler_fn)(obs_log_handler_fn *handler, void **param);
typedef void (*base_set_log_handler_fn)(obs_log_handler_fn handler, void *param);

typedef HRESULT (*rtwq_startup_fn)(void);
typedef HRESULT (*rtwq_shutdown_fn)(void);

#define LIVE_W 640
#define LIVE_H 360
#define LIVE_BYTES (LIVE_W * LIVE_H * 4)
#define DELTA_RING_CAP 120

static CRITICAL_SECTION g_lock;
static bool g_lock_init = false;
static bool g_active = false;
static bool g_raw_cb_added = false;
static HMODULE g_obs_mod = NULL;
static DLL_DIRECTORY_COOKIE g_cookie = NULL;
static HMODULE g_rtwq_mod = NULL;
static rtwq_shutdown_fn g_fn_rtwq_shutdown = NULL;

static wchar_t g_obs_dir_w[2049];
static char g_obs_dir_utf8[2049];
static wchar_t g_obs_config_dir_w[2048];
static wchar_t g_copied_mux_path_w[2049];
static bool g_copied_mux_helper = false;
static wchar_t g_copied_probe_paths_w[2][2049];
static bool g_copied_probe_flags[2] = { false, false };

static void remove_dir_recursive_w(const wchar_t *dir, int depth) {
    if (!dir || dir[0] == L'\0' || depth > 4) return;
    wchar_t pattern[2048];
    int pn = swprintf(pattern, 2048, L"%s\\*", dir);
    if (pn <= 0 || pn >= 2048) return;

    WIN32_FIND_DATAW fd;
    HANDLE h = FindFirstFileW(pattern, &fd);
    if (h != INVALID_HANDLE_VALUE) {
        do {
            if (wcscmp(fd.cFileName, L".") == 0 || wcscmp(fd.cFileName, L"..") == 0) {
                continue;
            }
            wchar_t child[2048];
            int cn = swprintf(child, 2048, L"%s\\%s", dir, fd.cFileName);
            if (cn <= 0 || cn >= 2048) continue;
            if ((fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0
                && (fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0) {
                remove_dir_recursive_w(child, depth + 1);
            } else {
                DeleteFileW(child);
            }
        } while (FindNextFileW(h, &fd));
        FindClose(h);
    }
    RemoveDirectoryW(dir);
}

static obs_startup_fn g_fn_startup = NULL;
static obs_shutdown_fn g_fn_shutdown = NULL;
static obs_initialized_fn g_fn_init = NULL;
static obs_add_data_path_fn g_fn_add_data_path = NULL;
static obs_add_module_path_fn g_fn_add_module_path = NULL;
static obs_open_module_fn g_fn_open_module = NULL;
static obs_init_module_fn g_fn_init_module = NULL;
static obs_post_load_modules_fn g_fn_post_load_modules = NULL;
static obs_reset_video_fn g_fn_reset_video = NULL;
static obs_set_video_levels_fn g_fn_set_video_levels = NULL;
static obs_reset_audio_fn g_fn_reset_audio = NULL;
static obs_reset_audio2_fn g_fn_reset_audio2 = NULL;
static obs_get_video_fn g_fn_get_video = NULL;
static obs_get_audio_fn g_fn_get_audio = NULL;
static obs_scene_create_fn g_fn_scene_create = NULL;
static obs_scene_get_source_fn g_fn_scene_get_source = NULL;
static obs_scene_add_fn g_fn_scene_add = NULL;
static obs_scene_release_fn g_fn_scene_release = NULL;
static obs_source_create_fn g_fn_source_create = NULL;
static obs_source_update_fn g_fn_source_update = NULL;
static obs_source_remove_fn g_fn_source_remove = NULL;
static obs_source_release_fn g_fn_source_release = NULL;
static obs_set_output_source_fn g_fn_set_output_source = NULL;
static obs_data_create_from_json_fn g_fn_data_from_json = NULL;
static obs_data_release_fn g_fn_data_release = NULL;
static obs_add_raw_video_callback_fn g_fn_add_raw_video_cb = NULL;
static obs_remove_raw_video_callback_fn g_fn_remove_raw_video_cb = NULL;
static obs_output_create_fn g_fn_output_create = NULL;
static obs_output_start_fn g_fn_output_start = NULL;
static obs_output_stop_fn g_fn_output_stop = NULL;
static obs_output_force_stop_fn g_fn_output_force_stop = NULL;
static obs_output_active_fn g_fn_output_active = NULL;
static obs_output_get_last_error_fn g_fn_output_last_error = NULL;
static obs_output_release_fn g_fn_output_release = NULL;
static obs_output_set_video_encoder_fn g_fn_output_set_venc = NULL;
static obs_output_set_audio_encoder_fn g_fn_output_set_aenc = NULL;
static obs_output_get_signal_handler_fn g_fn_output_signals = NULL;
static obs_video_encoder_create_fn g_fn_venc_create = NULL;
static obs_audio_encoder_create_fn g_fn_aenc_create = NULL;
static obs_encoder_set_video_fn g_fn_enc_set_video = NULL;
static obs_encoder_set_audio_fn g_fn_enc_set_audio = NULL;
static obs_encoder_release_fn g_fn_enc_release = NULL;
static signal_handler_connect_fn g_fn_sig_connect = NULL;
static signal_handler_disconnect_fn g_fn_sig_disconnect = NULL;
static calldata_get_data_fn g_fn_calldata_get_data = NULL;
static obs_wait_for_destroy_queue_fn g_fn_wait_destroy = NULL;
static obs_get_video_frame_time_fn g_fn_frame_time = NULL;
static obs_enum_encoder_types_fn g_fn_enum_enc_types = NULL;
static obs_get_source_properties_fn g_fn_get_src_props = NULL;
static obs_properties_get_fn g_fn_props_get = NULL;
static obs_properties_destroy_fn g_fn_props_destroy = NULL;
static obs_property_list_item_count_fn g_fn_prop_list_count = NULL;
static obs_property_list_item_name_fn g_fn_prop_list_name = NULL;
static obs_property_list_item_string_fn g_fn_prop_list_str = NULL;
static obs_source_set_muted_fn g_fn_source_set_muted = NULL;
static obs_source_set_volume_fn g_fn_source_set_vol = NULL;
static obs_output_set_reconnect_settings_fn g_fn_output_set_reconnect = NULL;
static obs_volmeter_create_fn g_fn_volmeter_create = NULL;
static obs_volmeter_destroy_fn g_fn_volmeter_destroy = NULL;
static obs_volmeter_attach_source_fn g_fn_volmeter_attach = NULL;
static obs_volmeter_detach_source_fn g_fn_volmeter_detach = NULL;
static obs_volmeter_add_callback_fn g_fn_volmeter_add_cb = NULL;
static obs_volmeter_remove_callback_fn g_fn_volmeter_remove_cb = NULL;
static base_get_log_handler_fn g_fn_get_log_handler = NULL;
static base_set_log_handler_fn g_fn_set_log_handler = NULL;
static obs_register_service_s_fn g_fn_reg_service = NULL;
static obs_enum_service_types_fn g_fn_enum_service_types = NULL;
static obs_service_create_fn g_fn_service_create = NULL;
static obs_service_release_fn g_fn_service_release = NULL;
static obs_output_set_service_fn g_fn_output_set_service = NULL;
static obs_output_get_total_bytes_fn g_fn_output_total_bytes = NULL;
static obs_output_get_total_frames_fn g_fn_output_total_frames = NULL;
static obs_output_get_frames_dropped_fn g_fn_output_frames_dropped = NULL;
static obs_output_get_congestion_fn g_fn_output_congestion = NULL;
static obs_output_get_proc_handler_fn g_fn_output_proc_handler = NULL;
static proc_handler_call_fn g_fn_proc_call = NULL;
static obs_transition_set_fn g_fn_trans_set = NULL;
static obs_transition_start_fn g_fn_trans_start = NULL;
static obs_transition_get_active_source_fn g_fn_trans_active = NULL;
static obs_source_filter_add_fn g_fn_flt_add = NULL;
static obs_source_filter_remove_fn g_fn_flt_remove = NULL;
static obs_source_get_filter_by_name_fn g_fn_flt_get = NULL;
static obs_source_set_enabled_fn g_fn_src_set_enabled = NULL;
static obs_source_get_flags_fn g_fn_src_get_flags = NULL;
static obs_source_set_flags_fn g_fn_src_set_flags = NULL;
static obs_source_set_sync_offset_fn g_fn_src_set_sync = NULL;
static obs_source_set_monitoring_type_fn g_fn_src_set_mon = NULL;
static obs_sceneitem_set_pos_fn g_fn_item_set_pos = NULL;
static obs_sceneitem_set_scale_fn g_fn_item_set_scale = NULL;
static obs_sceneitem_set_visible_fn g_fn_item_set_vis = NULL;
static obs_sceneitem_set_crop_fn g_fn_item_set_crop = NULL;
static obs_sceneitem_set_order_position_fn g_fn_item_set_order = NULL;
static obs_sceneitem_remove_fn g_fn_item_remove = NULL;
static obs_output_pause_fn g_fn_out_pause = NULL;
static obs_output_paused_fn g_fn_out_paused = NULL;
static obs_output_can_pause_fn g_fn_out_can_pause = NULL;
static obs_get_active_fps_fn g_fn_active_fps = NULL;
static obs_get_average_frame_time_ns_fn g_fn_avg_frame_ns = NULL;
static obs_get_lagged_frames_fn g_fn_lagged_frames = NULL;
static obs_get_total_frames_fn g_fn_total_frames = NULL;
static os_cpu_usage_info_start_fn g_fn_cpu_start = NULL;
static os_cpu_usage_info_query_fn g_fn_cpu_query = NULL;
static os_cpu_usage_info_destroy_fn g_fn_cpu_destroy = NULL;
static obs_enum_types_fn g_fn_enum_src_types = NULL;
static obs_enum_types_fn g_fn_enum_flt_types = NULL;
static obs_enum_types_fn g_fn_enum_trans_types = NULL;
static obs_enum_types_fn g_fn_enum_out_types = NULL;
static obs_log_handler_fn g_prev_log_handler = NULL;
static void *g_prev_log_param = NULL;
static bool g_log_handler_installed = false;

struct producer_rtmp_svc {
    char url[1024];
    char key[512];
};

static char g_next_rtmp_url[1024];
static char g_next_rtmp_key[512];
static bool g_rtmp_svc_registered = false;

static const char *rtmp_svc_name(void *type_data) {
    (void)type_data;
    return "Producer Custom RTMP";
}

static const char *rtmp_svc_protocol(void *data) {
    (void)data;
    return "RTMP";
}

static void *rtmp_svc_create(void *settings, void *service) {
    (void)settings;
    (void)service;
    struct producer_rtmp_svc *s = (struct producer_rtmp_svc *)calloc(1, sizeof(*s));
    if (!s) return NULL;
    strncpy(s->url, g_next_rtmp_url, sizeof(s->url) - 1);
    strncpy(s->key, g_next_rtmp_key, sizeof(s->key) - 1);
    return s;
}

static void rtmp_svc_destroy(void *data) {
    if (!data) return;
    SecureZeroMemory(data, sizeof(struct producer_rtmp_svc));
    free(data);
}

static const char *rtmp_svc_connect_info(void *data, uint32_t type) {
    const struct producer_rtmp_svc *s = (const struct producer_rtmp_svc *)data;
    if (!s) return NULL;
    if (type == 0) return s->url;
    if (type == 2) return s->key;
    return NULL;
}

static const char *rtmp_svc_url(void *data) {
    return rtmp_svc_connect_info(data, 0);
}

static const char *rtmp_svc_key(void *data) {
    return rtmp_svc_connect_info(data, 2);
}

static bool rtmp_svc_can_connect(void *data) {
    (void)data;
    return true;
}

static void obs_quiet_log_cb(int log_level, const char *msg, va_list args, void *param) {
    (void)log_level;
    (void)msg;
    (void)args;
    (void)param;
}

#define MAX_LIVE_SCENES 8

struct live_scene_entry {
    char name[128];
    void *scene;
    void *color_src;
    void *media_item;
};

static struct live_scene_entry g_scenes[MAX_LIVE_SCENES];
static int g_scene_count = 0;
static int g_active_scene_idx = 0;
static void *g_media_scene = NULL;
static void *g_transition = NULL;
static char g_transition_kind[64] = "fade_transition";
static uint32_t g_transition_ms = 300;
static uint32_t g_video_w = 1280;
static uint32_t g_video_h = 720;
static uint32_t g_video_fps = 30;
static void *g_cpu_info = NULL;

static void *g_scene = NULL;
static void *g_color_src = NULL;
static void *g_cam_src = NULL;
static void *g_cam_item = NULL;
static void *g_display_src = NULL;
static void *g_display_item = NULL;
static void *g_win_src = NULL;
static void *g_win_item = NULL;
static void *g_image_src = NULL;
static void *g_image_item = NULL;
static void *g_media_src = NULL;
static void *g_media_item = NULL;
static void *g_text_src = NULL;
static void *g_text_item = NULL;
static void *g_mic_src = NULL;
static void *g_mic_volmeter = NULL;
static bool g_mic_volmeter_cb_added = false;
static bool g_mic_muted = false;
static void *g_desktop_src = NULL;
static void *g_desktop_volmeter = NULL;
static bool g_desktop_volmeter_cb_added = false;
static bool g_desktop_muted = false;
static float g_desktop_db = -60.0f;
static float g_desktop_held_db = -60.0f;
static ULONGLONG g_desktop_hold_until_ms = 0;
static ULONGLONG g_desktop_clip_until_ms = 0;
static ULONGLONG g_desktop_last_ms = 0;
static void *g_vcam_out = NULL;
static bool g_vcam_active = false;
static void *g_output = NULL;
static void *g_venc = NULL;
static void *g_aenc = NULL;
static void *g_rec_signals = NULL;
static bool g_recording = false;
static volatile LONG g_rec_stop_received = 0;
static volatile LONG g_rec_stop_code = 0;

#define MAX_STREAM_SLOTS 4

struct rtmp_dest_slot {
    void *output;
    void *svc;
    void *venc;
    void *aenc;
    void *signals;
    bool active;
    volatile LONG stop_received;
    volatile LONG stop_code;
};

static struct rtmp_dest_slot g_stream_slots[MAX_STREAM_SLOTS];

static void *g_replay_out = NULL;
static void *g_replay_venc = NULL;
static void *g_replay_aenc = NULL;
static bool g_replay_active = false;

static uint8_t g_frame_rgba[LIVE_BYTES];
static bool g_has_frame = false;
static uint64_t g_frame_seq = 0;
static LARGE_INTEGER g_qpc_freq;
static int64_t g_last_qpc = 0;
static double g_delta_ms[DELTA_RING_CAP];
static uint32_t g_delta_count = 0;
static uint32_t g_delta_pos = 0;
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
        QueryPerformanceFrequency(&g_qpc_freq);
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

static void normalize_slashes_a(char *s) {
    for (; *s; s++) {
        if (*s == '\\') *s = '/';
    }
}

static void prepend_process_path_w(const wchar_t *dir_w) {
    DWORD need = GetEnvironmentVariableW(L"PATH", NULL, 0);
    size_t dir_len = wcslen(dir_w);
    if (need == 0) {
        SetEnvironmentVariableW(L"PATH", dir_w);
        return;
    }
    size_t total = dir_len + 1 + need + 2;
    wchar_t *buf = (wchar_t *)malloc(total * sizeof(wchar_t));
    if (!buf) return;
    wcscpy(buf, dir_w);
    buf[dir_len] = L';';
    DWORD got = GetEnvironmentVariableW(L"PATH", buf + dir_len + 1, need + 1);
    if (got > 0 && wcsstr(buf + dir_len + 1, dir_w) == NULL) {
        SetEnvironmentVariableW(L"PATH", buf);
    }
    free(buf);
}

static void json_escape_path(const char *src, char *dst, size_t dst_cap) {
    size_t j = 0;
    for (size_t i = 0; src[i] != '\0' && j + 2 < dst_cap; i++) {
        char c = src[i] == '\\' ? '/' : src[i];
        if (c == '"' || c == '\\') {
            dst[j++] = '\\';
        }
        dst[j++] = c;
    }
    dst[j] = '\0';
}

static int cmp_double(const void *a, const void *b) {
    double da = *(const double *)a;
    double db = *(const double *)b;
    return (da > db) - (da < db);
}

static void raw_video_cb(void *param, struct video_data_abi *frame) {
    (void)param;
    if (!frame || !frame->data[0] || frame->linesize[0] < LIVE_W * 4) return;
    if (!TryEnterCriticalSection(&g_lock)) return;

    const uint8_t *src = frame->data[0];
    uint32_t pitch = frame->linesize[0];
    for (uint32_t y = 0; y < LIVE_H; y++) {
        memcpy(g_frame_rgba + (size_t)y * LIVE_W * 4, src + (size_t)y * pitch, LIVE_W * 4);
    }
    g_has_frame = true;
    g_frame_seq++;

    LARGE_INTEGER now_qpc;
    QueryPerformanceCounter(&now_qpc);
    if (g_last_qpc > 0 && g_qpc_freq.QuadPart > 0 && now_qpc.QuadPart > g_last_qpc) {
        double dt_ms = (double)(now_qpc.QuadPart - g_last_qpc) * 1000.0 / (double)g_qpc_freq.QuadPart;
        if (dt_ms > 0.1 && dt_ms < 2000.0) {
            g_delta_ms[g_delta_pos] = dt_ms;
            g_delta_pos = (g_delta_pos + 1) % DELTA_RING_CAP;
            if (g_delta_count < DELTA_RING_CAP) g_delta_count++;
            double sum = 0.0;
            double sorted[DELTA_RING_CAP];
            for (uint32_t i = 0; i < g_delta_count; i++) {
                sum += g_delta_ms[i];
                sorted[i] = g_delta_ms[i];
            }
            if (sum > 0.0) {
                g_fps = (double)g_delta_count * 1000.0 / sum;
            }
            qsort(sorted, g_delta_count, sizeof(double), cmp_double);
            uint32_t p_idx = (uint32_t)(((double)(g_delta_count - 1)) * 0.99);
            g_p99_ms = sorted[p_idx];
        }
    }
    g_last_qpc = now_qpc.QuadPart;
    LeaveCriticalSection(&g_lock);
}

static int64_t decode_obs_stop_code(calldata_get_data_fn fn_get, const void *cd) {
    int64_t code = -4;
    if (fn_get && cd) {
        int64_t extracted = -4;
        if (fn_get(cd, "code", &extracted, sizeof(extracted))) {
            code = extracted;
        }
    }
    return code;
}

static void rec_stopped_cb(void *data, void *cd) {
    (void)data;
    int64_t code = decode_obs_stop_code(g_fn_calldata_get_data, cd);
    InterlockedExchange(&g_rec_stop_code, (LONG)code);
    InterlockedExchange(&g_rec_stop_received, 1);
}

static void record_stream_stop_signal(struct rtmp_dest_slot *slot, int64_t code) {
    if (!slot) return;
    InterlockedExchange(&slot->stop_code, (LONG)code);
    InterlockedExchange(&slot->stop_received, 1);
}

static void stream_stopped_cb(void *data, void *cd) {
    struct rtmp_dest_slot *slot = (struct rtmp_dest_slot *)data;
    if (!slot) return;
    int64_t code = decode_obs_stop_code(g_fn_calldata_get_data, cd);
    record_stream_stop_signal(slot, code);
}

static void redact_secret_inplace(char *buf, const char *secret) {
    if (!buf || !secret || secret[0] == '\0') return;
    size_t slen = strlen(secret);
    static const char kMask[] = "[REDACTED]";
    size_t mlen = sizeof(kMask) - 1;
    char tmp[1024];
    size_t i = 0;
    size_t j = 0;
    size_t blen = strlen(buf);
    while (i < blen && j + 1 < sizeof(tmp)) {
        if (i + slen <= blen && strncmp(buf + i, secret, slen) == 0) {
            size_t cp = mlen;
            if (j + cp >= sizeof(tmp)) cp = sizeof(tmp) - 1 - j;
            memcpy(tmp + j, kMask, cp);
            j += cp;
            i += slen;
        } else {
            tmp[j++] = buf[i++];
        }
    }
    tmp[j] = '\0';
    strncpy(buf, tmp, 511);
    buf[511] = '\0';
}

static void delete_file_with_retry(const wchar_t *path_w) {
    if (!path_w || path_w[0] == L'\0') return;
    for (int attempt = 0; attempt < 10; attempt++) {
        if (GetFileAttributesW(path_w) == INVALID_FILE_ATTRIBUTES) {
            break;
        }
        if (DeleteFileW(path_w)) {
            break;
        }
        Sleep(50);
    }
}

static void cleanup_mux_helper(void) {
    if (g_copied_mux_helper && g_copied_mux_path_w[0] != L'\0') {
        delete_file_with_retry(g_copied_mux_path_w);
    }
    g_copied_mux_helper = false;
    g_copied_mux_path_w[0] = L'\0';
}

static void cleanup_mux_helper_if_idle(void) {
    if (!g_recording && !g_replay_active) {
        cleanup_mux_helper();
    }
}

static void stage_probe_helpers(void) {
    static const wchar_t *const kHelpers[2] = {
        L"obs-amf-test.exe",
        L"obs-nvenc-test.exe"
    };
    wchar_t exe_w[2049];
    DWORD len = GetModuleFileNameW(NULL, exe_w, 2048);
    if (len == 0 || len >= 2048) return;
    wchar_t *sep = wcsrchr(exe_w, L'\\');
    if (!sep) return;
    *(sep + 1) = L'\0';

    for (int i = 0; i < 2; i++) {
        g_copied_probe_flags[i] = false;
        g_copied_probe_paths_w[i][0] = L'\0';
        wchar_t dst_w[2049];
        swprintf(dst_w, 2048, L"%s%s", exe_w, kHelpers[i]);
        if (GetFileAttributesW(dst_w) != INVALID_FILE_ATTRIBUTES) continue;
        wchar_t src_w[2049];
        swprintf(src_w, 2048, L"%s\\%s", g_obs_dir_w, kHelpers[i]);
        if (GetFileAttributesW(src_w) == INVALID_FILE_ATTRIBUTES) continue;
        if (CopyFileW(src_w, dst_w, TRUE)) {
            wcsncpy(g_copied_probe_paths_w[i], dst_w, 2048);
            g_copied_probe_paths_w[i][2048] = L'\0';
            g_copied_probe_flags[i] = true;
        }
    }
}

static void cleanup_probe_helpers(void) {
    for (int i = 0; i < 2; i++) {
        if (g_copied_probe_flags[i] && g_copied_probe_paths_w[i][0] != L'\0') {
            delete_file_with_retry(g_copied_probe_paths_w[i]);
        }
        g_copied_probe_flags[i] = false;
        g_copied_probe_paths_w[i][0] = L'\0';
    }
}

static void mic_volmeter_cb(
    void *param,
    const float magnitude[8],
    const float peak[8],
    const float input_peak[8]
) {
    (void)param;
    (void)magnitude;
    (void)input_peak;
    if (!TryEnterCriticalSection(&g_lock)) return;
    float p = peak[0];
    if (peak[1] > p) p = peak[1];
    if (p < -60.0f) p = -60.0f;
    if (p > 6.0f) p = 6.0f;

    ULONGLONG now = GetTickCount64();
    float dt = (g_last_meter_ms == 0 || now <= g_last_meter_ms) ? 0.016f : (float)(now - g_last_meter_ms) / 1000.0f;
    if (dt > 0.5f) dt = 0.5f;
    g_last_meter_ms = now;

    float decayed_smooth = g_peak_db - 24.0f * dt;
    g_peak_db = p > decayed_smooth ? p : decayed_smooth;
    if (p >= g_held_db || now >= g_hold_until_ms) {
        if (p >= g_held_db) {
            g_held_db = p;
            g_hold_until_ms = now + 1000u;
        } else {
            g_held_db -= 12.0f * dt;
            if (g_held_db < -60.0f) g_held_db = -60.0f;
        }
    }
    if (p >= -0.1f) {
        g_clip_until_ms = now + 2000u;
    }
    LeaveCriticalSection(&g_lock);
}

static void detach_mic_locked(void) {
    if (g_mic_volmeter) {
        if (g_mic_volmeter_cb_added && g_fn_volmeter_remove_cb) {
            g_fn_volmeter_remove_cb(g_mic_volmeter, mic_volmeter_cb, NULL);
        }
        g_mic_volmeter_cb_added = false;
        if (g_fn_volmeter_detach) g_fn_volmeter_detach(g_mic_volmeter);
        if (g_fn_volmeter_destroy) g_fn_volmeter_destroy(g_mic_volmeter);
        g_mic_volmeter = NULL;
    }
    if (g_fn_set_output_source) {
        g_fn_set_output_source(1, NULL);
    }
    if (g_mic_src) {
        if (g_fn_source_remove) g_fn_source_remove(g_mic_src);
        if (g_fn_source_release) g_fn_source_release(g_mic_src);
        g_mic_src = NULL;
    }
    g_peak_db = -60.0f;
    g_held_db = -60.0f;
}

static void detach_scene_source_locked(void **src_ptr, void **item_ptr) {
    if (item_ptr && *item_ptr) {
        if (g_fn_item_remove) {
            g_fn_item_remove(*item_ptr);
        }
        *item_ptr = NULL;
    }
    if (src_ptr && *src_ptr) {
        if (g_fn_source_remove) g_fn_source_remove(*src_ptr);
        if (g_fn_source_release) g_fn_source_release(*src_ptr);
        *src_ptr = NULL;
    }
}

static void detach_camera_locked(void) {
    detach_scene_source_locked(&g_cam_src, &g_cam_item);
}

static void detach_display_locked(void) {
    detach_scene_source_locked(&g_display_src, &g_display_item);
}

static void detach_window_locked(void) {
    detach_scene_source_locked(&g_win_src, &g_win_item);
}

static void detach_image_locked(void) {
    detach_scene_source_locked(&g_image_src, &g_image_item);
}

static void detach_media_locked(void) {
    detach_scene_source_locked(&g_media_src, &g_media_item);
}

static void detach_text_locked(void) {
    detach_scene_source_locked(&g_text_src, &g_text_item);
}

static void desktop_volmeter_cb(
    void *param,
    const float magnitude[8],
    const float peak[8],
    const float input_peak[8]
) {
    (void)param;
    (void)magnitude;
    (void)input_peak;
    if (!TryEnterCriticalSection(&g_lock)) return;
    float p = peak[0];
    if (peak[1] > p) p = peak[1];
    if (p < -60.0f) p = -60.0f;
    if (p > 6.0f) p = 6.0f;

    ULONGLONG now = GetTickCount64();
    float dt = (g_desktop_last_ms == 0 || now <= g_desktop_last_ms) ? 0.016f : (float)(now - g_desktop_last_ms) / 1000.0f;
    if (dt > 0.5f) dt = 0.5f;
    g_desktop_last_ms = now;

    float decayed_smooth = g_desktop_db - 24.0f * dt;
    g_desktop_db = p > decayed_smooth ? p : decayed_smooth;
    if (p >= g_desktop_held_db || now >= g_desktop_hold_until_ms) {
        if (p >= g_desktop_held_db) {
            g_desktop_held_db = p;
            g_desktop_hold_until_ms = now + 1000u;
        } else {
            g_desktop_held_db -= 12.0f * dt;
            if (g_desktop_held_db < -60.0f) g_desktop_held_db = -60.0f;
        }
    }
    if (p >= -0.1f) {
        g_desktop_clip_until_ms = now + 2000u;
    }
    LeaveCriticalSection(&g_lock);
}

static void detach_desktop_locked(void) {
    if (g_desktop_volmeter) {
        if (g_desktop_volmeter_cb_added && g_fn_volmeter_remove_cb) {
            g_fn_volmeter_remove_cb(g_desktop_volmeter, desktop_volmeter_cb, NULL);
        }
        g_desktop_volmeter_cb_added = false;
        if (g_fn_volmeter_detach) g_fn_volmeter_detach(g_desktop_volmeter);
        if (g_fn_volmeter_destroy) g_fn_volmeter_destroy(g_desktop_volmeter);
        g_desktop_volmeter = NULL;
    }
    if (g_fn_set_output_source) g_fn_set_output_source(2, NULL);
    if (g_desktop_src) {
        if (g_fn_source_release) g_fn_source_release(g_desktop_src);
        g_desktop_src = NULL;
    }
    g_desktop_db = -60.0f;
    g_desktop_held_db = -60.0f;
}

static void stop_vcam_locked(void) {
    if (g_vcam_out) {
        if (g_fn_output_stop) g_fn_output_stop(g_vcam_out);
        if (g_fn_output_release) g_fn_output_release(g_vcam_out);
        g_vcam_out = NULL;
    }
    g_vcam_active = false;
}

static void clear_obs_fns(void) {
    g_fn_startup = NULL; g_fn_shutdown = NULL; g_fn_init = NULL;
    g_fn_add_data_path = NULL; g_fn_add_module_path = NULL;
    g_fn_open_module = NULL; g_fn_init_module = NULL; g_fn_post_load_modules = NULL;
    g_fn_reset_video = NULL; g_fn_set_video_levels = NULL;
    g_fn_reset_audio = NULL; g_fn_reset_audio2 = NULL;
    g_fn_get_video = NULL; g_fn_get_audio = NULL;
    g_fn_scene_create = NULL; g_fn_scene_get_source = NULL;
    g_fn_scene_add = NULL; g_fn_scene_release = NULL;
    g_fn_source_create = NULL; g_fn_source_update = NULL;
    g_fn_source_remove = NULL; g_fn_source_release = NULL;
    g_fn_set_output_source = NULL; g_fn_data_from_json = NULL; g_fn_data_release = NULL;
    g_fn_add_raw_video_cb = NULL; g_fn_remove_raw_video_cb = NULL;
    g_fn_output_create = NULL; g_fn_output_start = NULL; g_fn_output_stop = NULL;
    g_fn_output_force_stop = NULL; g_fn_output_active = NULL;
    g_fn_output_last_error = NULL; g_fn_output_release = NULL;
    g_fn_output_set_venc = NULL; g_fn_output_set_aenc = NULL;
    g_fn_output_signals = NULL; g_fn_venc_create = NULL; g_fn_aenc_create = NULL;
    g_fn_enc_set_video = NULL; g_fn_enc_set_audio = NULL; g_fn_enc_release = NULL;
    g_fn_sig_connect = NULL; g_fn_sig_disconnect = NULL; g_fn_calldata_get_data = NULL;
    g_fn_wait_destroy = NULL; g_fn_frame_time = NULL; g_fn_enum_enc_types = NULL;
    g_fn_get_src_props = NULL; g_fn_props_get = NULL; g_fn_props_destroy = NULL;
    g_fn_prop_list_count = NULL; g_fn_prop_list_name = NULL; g_fn_prop_list_str = NULL;
    g_fn_source_set_muted = NULL; g_fn_source_set_vol = NULL; g_fn_output_set_reconnect = NULL;
    g_fn_volmeter_create = NULL; g_fn_volmeter_destroy = NULL;
    g_fn_volmeter_attach = NULL; g_fn_volmeter_detach = NULL;
    g_fn_volmeter_add_cb = NULL; g_fn_volmeter_remove_cb = NULL;
    g_fn_get_log_handler = NULL; g_fn_set_log_handler = NULL;
    g_fn_reg_service = NULL; g_fn_enum_service_types = NULL;
    g_fn_service_create = NULL; g_fn_service_release = NULL;
    g_fn_output_set_service = NULL; g_fn_output_total_bytes = NULL;
    g_fn_output_total_frames = NULL; g_fn_output_frames_dropped = NULL;
    g_fn_output_congestion = NULL; g_fn_output_proc_handler = NULL;
    g_fn_proc_call = NULL;
    g_fn_trans_set = NULL; g_fn_trans_start = NULL; g_fn_trans_active = NULL;
    g_fn_flt_add = NULL; g_fn_flt_remove = NULL; g_fn_flt_get = NULL;
    g_fn_src_set_enabled = NULL; g_fn_src_get_flags = NULL; g_fn_src_set_flags = NULL;
    g_fn_src_set_sync = NULL; g_fn_src_set_mon = NULL;
    g_fn_item_set_pos = NULL; g_fn_item_set_scale = NULL; g_fn_item_set_vis = NULL;
    g_fn_item_set_crop = NULL; g_fn_item_set_order = NULL; g_fn_item_remove = NULL;
    g_fn_out_pause = NULL; g_fn_out_paused = NULL; g_fn_out_can_pause = NULL;
    g_fn_active_fps = NULL; g_fn_avg_frame_ns = NULL;
    g_fn_lagged_frames = NULL; g_fn_total_frames = NULL;
    g_fn_cpu_start = NULL; g_fn_cpu_query = NULL; g_fn_cpu_destroy = NULL;
    g_fn_enum_src_types = NULL; g_fn_enum_flt_types = NULL;
    g_fn_enum_trans_types = NULL; g_fn_enum_out_types = NULL;
    g_rtmp_svc_registered = false;
}

static void teardown_locked(bool call_shutdown) {
    if (g_raw_cb_added && g_fn_remove_raw_video_cb) {
        g_fn_remove_raw_video_cb(raw_video_cb, NULL);
    }
    g_raw_cb_added = false;

    stop_vcam_locked();
    detach_mic_locked();
    detach_desktop_locked();
    detach_camera_locked();
    detach_display_locked();
    detach_window_locked();
    detach_image_locked();
    detach_media_locked();
    detach_text_locked();

    if (g_fn_set_output_source) {
        g_fn_set_output_source(0, NULL);
        g_fn_set_output_source(1, NULL);
        g_fn_set_output_source(2, NULL);
    }
    if (g_transition) {
        if (g_fn_source_release) g_fn_source_release(g_transition);
        g_transition = NULL;
    }
    for (int i = 0; i < g_scene_count; i++) {
        if (g_scenes[i].media_item && g_fn_item_remove) {
            g_fn_item_remove(g_scenes[i].media_item);
            g_scenes[i].media_item = NULL;
        }
        if (g_scenes[i].color_src) {
            if (g_fn_source_remove) g_fn_source_remove(g_scenes[i].color_src);
            if (g_fn_source_release) g_fn_source_release(g_scenes[i].color_src);
            g_scenes[i].color_src = NULL;
        }
        if (g_scenes[i].scene) {
            void *sc_src = g_fn_scene_get_source ? g_fn_scene_get_source(g_scenes[i].scene) : NULL;
            if (sc_src && g_fn_source_remove) g_fn_source_remove(sc_src);
            if (g_fn_scene_release) g_fn_scene_release(g_scenes[i].scene);
            g_scenes[i].scene = NULL;
        }
        g_scenes[i].name[0] = '\0';
    }
    g_scene_count = 0;
    g_active_scene_idx = 0;
    g_scene = NULL;
    g_color_src = NULL;
    if (g_media_scene) {
        void *ms_src = g_fn_scene_get_source ? g_fn_scene_get_source(g_media_scene) : NULL;
        if (ms_src && g_fn_source_remove) g_fn_source_remove(ms_src);
        if (g_fn_scene_release) g_fn_scene_release(g_media_scene);
        g_media_scene = NULL;
    }
    if (g_cpu_info && g_fn_cpu_destroy) {
        g_fn_cpu_destroy(g_cpu_info);
    }
    g_cpu_info = NULL;
    if (g_fn_wait_destroy) g_fn_wait_destroy();
    if (call_shutdown && g_fn_shutdown) g_fn_shutdown();
    if (g_log_handler_installed && g_fn_set_log_handler) {
        g_fn_set_log_handler(g_prev_log_handler, g_prev_log_param);
        g_prev_log_handler = NULL;
        g_prev_log_param = NULL;
        g_log_handler_installed = false;
    }

    clear_obs_fns();
    if (g_obs_mod) {
        FreeLibrary(g_obs_mod);
        g_obs_mod = NULL;
    }
    if (g_obs_config_dir_w[0] != L'\0') {
        remove_dir_recursive_w(g_obs_config_dir_w, 0);
        g_obs_config_dir_w[0] = L'\0';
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
    cleanup_probe_helpers();
    cleanup_mux_helper();
    g_active = false;
    g_has_frame = false;
    g_frame_seq = 0;
    g_last_qpc = 0;
    g_delta_count = 0;
    g_delta_pos = 0;
}

static bool load_obs_symbols(HMODULE mod) {
    g_fn_startup = (obs_startup_fn)GetProcAddress(mod, "obs_startup");
    g_fn_shutdown = (obs_shutdown_fn)GetProcAddress(mod, "obs_shutdown");
    g_fn_init = (obs_initialized_fn)GetProcAddress(mod, "obs_initialized");
    g_fn_add_data_path = (obs_add_data_path_fn)GetProcAddress(mod, "obs_add_data_path");
    g_fn_add_module_path = (obs_add_module_path_fn)GetProcAddress(mod, "obs_add_module_path");
    g_fn_open_module = (obs_open_module_fn)GetProcAddress(mod, "obs_open_module");
    g_fn_init_module = (obs_init_module_fn)GetProcAddress(mod, "obs_init_module");
    g_fn_post_load_modules = (obs_post_load_modules_fn)GetProcAddress(mod, "obs_post_load_modules");
    g_fn_reset_video = (obs_reset_video_fn)GetProcAddress(mod, "obs_reset_video");
    g_fn_set_video_levels = (obs_set_video_levels_fn)GetProcAddress(mod, "obs_set_video_levels");
    g_fn_reset_audio = (obs_reset_audio_fn)GetProcAddress(mod, "obs_reset_audio");
    g_fn_reset_audio2 = (obs_reset_audio2_fn)GetProcAddress(mod, "obs_reset_audio2");
    g_fn_get_video = (obs_get_video_fn)GetProcAddress(mod, "obs_get_video");
    g_fn_get_audio = (obs_get_audio_fn)GetProcAddress(mod, "obs_get_audio");
    g_fn_scene_create = (obs_scene_create_fn)GetProcAddress(mod, "obs_scene_create");
    g_fn_scene_get_source = (obs_scene_get_source_fn)GetProcAddress(mod, "obs_scene_get_source");
    g_fn_scene_add = (obs_scene_add_fn)GetProcAddress(mod, "obs_scene_add");
    g_fn_scene_release = (obs_scene_release_fn)GetProcAddress(mod, "obs_scene_release");
    g_fn_source_create = (obs_source_create_fn)GetProcAddress(mod, "obs_source_create");
    g_fn_source_update = (obs_source_update_fn)GetProcAddress(mod, "obs_source_update");
    g_fn_source_remove = (obs_source_remove_fn)GetProcAddress(mod, "obs_source_remove");
    g_fn_source_release = (obs_source_release_fn)GetProcAddress(mod, "obs_source_release");
    g_fn_set_output_source = (obs_set_output_source_fn)GetProcAddress(mod, "obs_set_output_source");
    g_fn_data_from_json = (obs_data_create_from_json_fn)GetProcAddress(mod, "obs_data_create_from_json");
    g_fn_data_release = (obs_data_release_fn)GetProcAddress(mod, "obs_data_release");
    g_fn_add_raw_video_cb = (obs_add_raw_video_callback_fn)GetProcAddress(mod, "obs_add_raw_video_callback");
    g_fn_remove_raw_video_cb = (obs_remove_raw_video_callback_fn)GetProcAddress(mod, "obs_remove_raw_video_callback");
    g_fn_output_create = (obs_output_create_fn)GetProcAddress(mod, "obs_output_create");
    g_fn_output_start = (obs_output_start_fn)GetProcAddress(mod, "obs_output_start");
    g_fn_output_stop = (obs_output_stop_fn)GetProcAddress(mod, "obs_output_stop");
    g_fn_output_force_stop = (obs_output_force_stop_fn)GetProcAddress(mod, "obs_output_force_stop");
    g_fn_output_active = (obs_output_active_fn)GetProcAddress(mod, "obs_output_active");
    g_fn_output_last_error = (obs_output_get_last_error_fn)GetProcAddress(mod, "obs_output_get_last_error");
    g_fn_output_release = (obs_output_release_fn)GetProcAddress(mod, "obs_output_release");
    g_fn_output_set_venc = (obs_output_set_video_encoder_fn)GetProcAddress(mod, "obs_output_set_video_encoder");
    g_fn_output_set_aenc = (obs_output_set_audio_encoder_fn)GetProcAddress(mod, "obs_output_set_audio_encoder");
    g_fn_output_signals = (obs_output_get_signal_handler_fn)GetProcAddress(mod, "obs_output_get_signal_handler");
    g_fn_venc_create = (obs_video_encoder_create_fn)GetProcAddress(mod, "obs_video_encoder_create");
    g_fn_aenc_create = (obs_audio_encoder_create_fn)GetProcAddress(mod, "obs_audio_encoder_create");
    g_fn_enc_set_video = (obs_encoder_set_video_fn)GetProcAddress(mod, "obs_encoder_set_video");
    g_fn_enc_set_audio = (obs_encoder_set_audio_fn)GetProcAddress(mod, "obs_encoder_set_audio");
    g_fn_enc_release = (obs_encoder_release_fn)GetProcAddress(mod, "obs_encoder_release");
    g_fn_sig_connect = (signal_handler_connect_fn)GetProcAddress(mod, "signal_handler_connect");
    g_fn_sig_disconnect = (signal_handler_disconnect_fn)GetProcAddress(mod, "signal_handler_disconnect");
    g_fn_calldata_get_data = (calldata_get_data_fn)GetProcAddress(mod, "calldata_get_data");
    g_fn_wait_destroy = (obs_wait_for_destroy_queue_fn)GetProcAddress(mod, "obs_wait_for_destroy_queue");
    g_fn_frame_time = (obs_get_video_frame_time_fn)GetProcAddress(mod, "obs_get_video_frame_time");
    g_fn_enum_enc_types = (obs_enum_encoder_types_fn)GetProcAddress(mod, "obs_enum_encoder_types");
    g_fn_get_src_props = (obs_get_source_properties_fn)GetProcAddress(mod, "obs_get_source_properties");
    g_fn_props_get = (obs_properties_get_fn)GetProcAddress(mod, "obs_properties_get");
    g_fn_props_destroy = (obs_properties_destroy_fn)GetProcAddress(mod, "obs_properties_destroy");
    g_fn_prop_list_count = (obs_property_list_item_count_fn)GetProcAddress(mod, "obs_property_list_item_count");
    g_fn_prop_list_name = (obs_property_list_item_name_fn)GetProcAddress(mod, "obs_property_list_item_name");
    g_fn_prop_list_str = (obs_property_list_item_string_fn)GetProcAddress(mod, "obs_property_list_item_string");
    g_fn_source_set_muted = (obs_source_set_muted_fn)GetProcAddress(mod, "obs_source_set_muted");
    g_fn_source_set_vol = (obs_source_set_volume_fn)GetProcAddress(mod, "obs_source_set_volume");
    g_fn_output_set_reconnect = (obs_output_set_reconnect_settings_fn)GetProcAddress(mod, "obs_output_set_reconnect_settings");
    g_fn_volmeter_create = (obs_volmeter_create_fn)GetProcAddress(mod, "obs_volmeter_create");
    g_fn_volmeter_destroy = (obs_volmeter_destroy_fn)GetProcAddress(mod, "obs_volmeter_destroy");
    g_fn_volmeter_attach = (obs_volmeter_attach_source_fn)GetProcAddress(mod, "obs_volmeter_attach_source");
    g_fn_volmeter_detach = (obs_volmeter_detach_source_fn)GetProcAddress(mod, "obs_volmeter_detach_source");
    g_fn_volmeter_add_cb = (obs_volmeter_add_callback_fn)GetProcAddress(mod, "obs_volmeter_add_callback");
    g_fn_volmeter_remove_cb = (obs_volmeter_remove_callback_fn)GetProcAddress(mod, "obs_volmeter_remove_callback");
    g_fn_get_log_handler = (base_get_log_handler_fn)GetProcAddress(mod, "base_get_log_handler");
    g_fn_set_log_handler = (base_set_log_handler_fn)GetProcAddress(mod, "base_set_log_handler");
    g_fn_reg_service = (obs_register_service_s_fn)GetProcAddress(mod, "obs_register_service_s");
    g_fn_enum_service_types = (obs_enum_service_types_fn)GetProcAddress(mod, "obs_enum_service_types");
    g_fn_service_create = (obs_service_create_fn)GetProcAddress(mod, "obs_service_create");
    g_fn_service_release = (obs_service_release_fn)GetProcAddress(mod, "obs_service_release");
    g_fn_output_set_service = (obs_output_set_service_fn)GetProcAddress(mod, "obs_output_set_service");
    g_fn_output_total_bytes = (obs_output_get_total_bytes_fn)GetProcAddress(mod, "obs_output_get_total_bytes");
    g_fn_output_total_frames = (obs_output_get_total_frames_fn)GetProcAddress(mod, "obs_output_get_total_frames");
    g_fn_output_frames_dropped = (obs_output_get_frames_dropped_fn)GetProcAddress(mod, "obs_output_get_frames_dropped");
    g_fn_output_congestion = (obs_output_get_congestion_fn)GetProcAddress(mod, "obs_output_get_congestion");
    g_fn_output_proc_handler = (obs_output_get_proc_handler_fn)GetProcAddress(mod, "obs_output_get_proc_handler");
    g_fn_proc_call = (proc_handler_call_fn)GetProcAddress(mod, "proc_handler_call");
    g_fn_trans_set = (obs_transition_set_fn)GetProcAddress(mod, "obs_transition_set");
    g_fn_trans_start = (obs_transition_start_fn)GetProcAddress(mod, "obs_transition_start");
    g_fn_trans_active = (obs_transition_get_active_source_fn)GetProcAddress(mod, "obs_transition_get_active_source");
    g_fn_flt_add = (obs_source_filter_add_fn)GetProcAddress(mod, "obs_source_filter_add");
    g_fn_flt_remove = (obs_source_filter_remove_fn)GetProcAddress(mod, "obs_source_filter_remove");
    g_fn_flt_get = (obs_source_get_filter_by_name_fn)GetProcAddress(mod, "obs_source_get_filter_by_name");
    g_fn_src_set_enabled = (obs_source_set_enabled_fn)GetProcAddress(mod, "obs_source_set_enabled");
    g_fn_src_get_flags = (obs_source_get_flags_fn)GetProcAddress(mod, "obs_source_get_flags");
    g_fn_src_set_flags = (obs_source_set_flags_fn)GetProcAddress(mod, "obs_source_set_flags");
    g_fn_src_set_sync = (obs_source_set_sync_offset_fn)GetProcAddress(mod, "obs_source_set_sync_offset");
    g_fn_src_set_mon = (obs_source_set_monitoring_type_fn)GetProcAddress(mod, "obs_source_set_monitoring_type");
    g_fn_item_set_pos = (obs_sceneitem_set_pos_fn)GetProcAddress(mod, "obs_sceneitem_set_pos");
    g_fn_item_set_scale = (obs_sceneitem_set_scale_fn)GetProcAddress(mod, "obs_sceneitem_set_scale");
    g_fn_item_set_vis = (obs_sceneitem_set_visible_fn)GetProcAddress(mod, "obs_sceneitem_set_visible");
    g_fn_item_set_crop = (obs_sceneitem_set_crop_fn)GetProcAddress(mod, "obs_sceneitem_set_crop");
    g_fn_item_set_order = (obs_sceneitem_set_order_position_fn)GetProcAddress(mod, "obs_sceneitem_set_order_position");
    g_fn_item_remove = (obs_sceneitem_remove_fn)GetProcAddress(mod, "obs_sceneitem_remove");
    g_fn_out_pause = (obs_output_pause_fn)GetProcAddress(mod, "obs_output_pause");
    g_fn_out_paused = (obs_output_paused_fn)GetProcAddress(mod, "obs_output_paused");
    g_fn_out_can_pause = (obs_output_can_pause_fn)GetProcAddress(mod, "obs_output_can_pause");
    g_fn_active_fps = (obs_get_active_fps_fn)GetProcAddress(mod, "obs_get_active_fps");
    g_fn_avg_frame_ns = (obs_get_average_frame_time_ns_fn)GetProcAddress(mod, "obs_get_average_frame_time_ns");
    g_fn_lagged_frames = (obs_get_lagged_frames_fn)GetProcAddress(mod, "obs_get_lagged_frames");
    g_fn_total_frames = (obs_get_total_frames_fn)GetProcAddress(mod, "obs_get_total_frames");
    g_fn_cpu_start = (os_cpu_usage_info_start_fn)GetProcAddress(mod, "os_cpu_usage_info_start");
    g_fn_cpu_query = (os_cpu_usage_info_query_fn)GetProcAddress(mod, "os_cpu_usage_info_query");
    g_fn_cpu_destroy = (os_cpu_usage_info_destroy_fn)GetProcAddress(mod, "os_cpu_usage_info_destroy");
    g_fn_enum_src_types = (obs_enum_types_fn)GetProcAddress(mod, "obs_enum_source_types");
    g_fn_enum_flt_types = (obs_enum_types_fn)GetProcAddress(mod, "obs_enum_filter_types");
    g_fn_enum_trans_types = (obs_enum_types_fn)GetProcAddress(mod, "obs_enum_transition_types");
    g_fn_enum_out_types = (obs_enum_types_fn)GetProcAddress(mod, "obs_enum_output_types");

    return g_fn_startup && g_fn_shutdown && g_fn_init && g_fn_add_data_path
        && g_fn_reset_video && g_fn_reset_audio && g_fn_get_video && g_fn_get_audio
        && g_fn_scene_create && g_fn_scene_get_source && g_fn_scene_add && g_fn_scene_release
        && g_fn_source_create && g_fn_source_release && g_fn_set_output_source
        && g_fn_data_from_json && g_fn_data_release
        && g_fn_add_raw_video_cb && g_fn_remove_raw_video_cb
        && g_fn_output_create && g_fn_output_start && g_fn_output_stop && g_fn_output_active
        && g_fn_output_release && g_fn_output_set_venc && g_fn_output_set_aenc
        && g_fn_venc_create && g_fn_aenc_create && g_fn_enc_set_video && g_fn_enc_set_audio
        && g_fn_enc_release && g_fn_wait_destroy && g_fn_enum_enc_types;
}

static bool encoder_type_exists(const char *wanted) {
    if (!g_fn_enum_enc_types || !wanted || wanted[0] == '\0') return false;
    const char *id = NULL;
    for (size_t i = 0; g_fn_enum_enc_types(i, &id); i++) {
        if (id && strcmp(id, wanted) == 0) return true;
    }
    return false;
}

static void load_safe_core_modules(const char *obs_root_utf8) {
    static const char *const kModules[] = {
        "image-source",
        "obs-transitions",
        "obs-filters",
        "obs-ffmpeg",
        "obs-x264",
        "obs-nvenc",
        "obs-outputs",
        "obs-text",
        "obs-webrtc",
        "win-wasapi",
        "win-dshow",
        "win-capture",
    };
    if (!g_fn_add_module_path || !g_fn_open_module || !g_fn_init_module) return;

    char bin_dir[2200];
    char dll_path[2300];
    char core_data_dir[2300];
    char legacy_data_dir[2300];
    for (size_t i = 0; i < sizeof(kModules) / sizeof(kModules[0]); i++) {
        const char *m = kModules[i];
        snprintf(bin_dir, sizeof(bin_dir), "%s/core/%s", obs_root_utf8, m);
        snprintf(dll_path, sizeof(dll_path), "%s/core/%s/%s.dll", obs_root_utf8, m, m);
        snprintf(core_data_dir, sizeof(core_data_dir), "%s/core/%s/data", obs_root_utf8, m);
        snprintf(legacy_data_dir, sizeof(legacy_data_dir), "%s/data/obs-plugins/%s", obs_root_utf8, m);
        g_fn_add_module_path(bin_dir, legacy_data_dir);
        g_fn_add_module_path(bin_dir, core_data_dir);

        wchar_t wdll[2300];
        if (MultiByteToWideChar(CP_UTF8, 0, dll_path, -1, wdll, 2300) <= 0) continue;
        if (GetFileAttributesW(wdll) == INVALID_FILE_ATTRIBUTES) continue;

        const char *data_dir = legacy_data_dir;
        wchar_t wdata[2300];
        if (MultiByteToWideChar(CP_UTF8, 0, core_data_dir, -1, wdata, 2300) > 0
            && GetFileAttributesW(wdata) != INVALID_FILE_ATTRIBUTES) {
            data_dir = core_data_dir;
        }

        void *mod = NULL;
        int rc = g_fn_open_module(&mod, dll_path, data_dir);
        if (rc == 0 && mod) {
            g_fn_init_module(mod);
        }
    }
    if (g_fn_post_load_modules) g_fn_post_load_modules();
}

static void register_offline_rtmp_service_locked(void) {
    if (g_rtmp_svc_registered || !g_fn_reg_service) return;
    if (g_fn_enum_service_types) {
        const char *id = NULL;
        for (size_t i = 0; g_fn_enum_service_types(i, &id); i++) {
            if (id && strcmp(id, "producer_rtmp_custom") == 0) {
                g_rtmp_svc_registered = true;
                return;
            }
        }
    }
    struct obs_service_info_abi info;
    memset(&info, 0, sizeof(info));
    info.id = "producer_rtmp_custom";
    info.get_name = rtmp_svc_name;
    info.create = rtmp_svc_create;
    info.destroy = rtmp_svc_destroy;
    info.get_url = rtmp_svc_url;
    info.get_key = rtmp_svc_key;
    info.get_protocol = rtmp_svc_protocol;
    info.get_connect_info = rtmp_svc_connect_info;
    info.can_try_to_connect = rtmp_svc_can_connect;
    g_fn_reg_service(&info, sizeof(info));
    g_rtmp_svc_registered = true;
}

// Returns 1 if live OBS D3D11 + 48kHz audio session started safely, 0 on refusal/failure.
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

    char obs_dll_utf8[2049];
    memcpy(obs_dll_utf8, dll_path_ptr, dll_path_len);
    obs_dll_utf8[dll_path_len] = '\0';

    wchar_t wpath[2049];
    if (MultiByteToWideChar(CP_UTF8, 0, obs_dll_utf8, -1, wpath, 2048) <= 0) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to convert obs.dll path.");
        return 0;
    }

    wcsncpy(g_obs_dir_w, wpath, 2048);
    g_obs_dir_w[2048] = L'\0';
    wchar_t *wsep = wcsrchr(g_obs_dir_w, L'\\');
    wchar_t *wfwd = wcsrchr(g_obs_dir_w, L'/');
    if (wfwd && (!wsep || wfwd > wsep)) wsep = wfwd;
    if (wsep) {
        *wsep = L'\0';
        g_cookie = AddDllDirectory(g_obs_dir_w);
        prepend_process_path_w(g_obs_dir_w);
    }

    // Derive forward-slash <obs_dir> and <obs_root> (<root>/bin/64bit/obs.dll)
    normalize_slashes_a(obs_dll_utf8);
    char obs_dir_utf8[2049];
    char obs_root_utf8[2049];
    strncpy(obs_dir_utf8, obs_dll_utf8, 2048);
    obs_dir_utf8[2048] = '\0';
    char *s = strrchr(obs_dir_utf8, '/');
    if (s) *s = '\0';
    strncpy(g_obs_dir_utf8, obs_dir_utf8, 2048);
    g_obs_dir_utf8[2048] = '\0';
    strncpy(obs_root_utf8, obs_dir_utf8, 2048);
    obs_root_utf8[2048] = '\0';
    s = strrchr(obs_root_utf8, '/');
    if (s) *s = '\0';
    s = strrchr(obs_root_utf8, '/');
    if (s) *s = '\0';

    g_rtwq_mod = LoadLibraryW(L"rtworkq.dll");
    if (g_rtwq_mod) {
        rtwq_startup_fn fn_rtwq_start = (rtwq_startup_fn)GetProcAddress(g_rtwq_mod, "RtwqStartup");
        g_fn_rtwq_shutdown = (rtwq_shutdown_fn)GetProcAddress(g_rtwq_mod, "RtwqShutdown");
        if (fn_rtwq_start) fn_rtwq_start();
    }

    g_obs_mod = LoadLibraryExW(wpath, NULL, 0x00000100u | 0x00001000u);
    if (!g_obs_mod) {
        teardown_locked(false);
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Could not load obs.dll for live session.");
        return 0;
    }

    if (!load_obs_symbols(g_obs_mod)) {
        teardown_locked(false);
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Required OBS 33 capture/recording symbols are unavailable.");
        return 0;
    }

    if (g_fn_set_log_handler && !g_log_handler_installed) {
        g_prev_log_handler = NULL;
        g_prev_log_param = NULL;
        if (g_fn_get_log_handler) {
            g_fn_get_log_handler(&g_prev_log_handler, &g_prev_log_param);
        }
        g_fn_set_log_handler(obs_quiet_log_cb, NULL);
        g_log_handler_installed = true;
    }

    bool started_here = false;
    if (!g_fn_init()) {
        wchar_t tmp_root[1800];
        DWORD tlen = GetTempPathW(1800, tmp_root);
        char cfg_utf8[2048];
        cfg_utf8[0] = '\0';
        if (tlen > 0 && tlen < 1800) {
            while (tlen > 0 && (tmp_root[tlen - 1] == L'\\' || tmp_root[tlen - 1] == L'/')) {
                tmp_root[--tlen] = L'\0';
            }
            int wn = swprintf(g_obs_config_dir_w, 2048, L"%s\\producer-blood-obs-%lu",
                tmp_root, (unsigned long)GetCurrentProcessId());
            if (wn > 0 && wn < 2048) {
                CreateDirectoryW(g_obs_config_dir_w, NULL);
                if (WideCharToMultiByte(CP_UTF8, 0, g_obs_config_dir_w, -1, cfg_utf8, (int)sizeof(cfg_utf8), NULL, NULL) > 0) {
                    normalize_slashes_a(cfg_utf8);
                } else {
                    cfg_utf8[0] = '\0';
                }
            } else {
                g_obs_config_dir_w[0] = L'\0';
            }
        }
        if (!g_fn_startup("en-US", cfg_utf8[0] ? cfg_utf8 : NULL, NULL)) {
            teardown_locked(false);
            LeaveCriticalSection(&g_lock);
            write_err(err_buf, err_cap, out_err_len, "obs_startup returned false; staying in safe synthetic mode.");
            return 0;
        }
        started_here = true;
    }

    char data_libobs[2200];
    snprintf(data_libobs, sizeof(data_libobs), "%s/data/libobs/", obs_root_utf8);
    g_fn_add_data_path(data_libobs);

    char d3d11_path[2200];
    snprintf(d3d11_path, sizeof(d3d11_path), "%s/libobs-d3d11.dll", obs_dir_utf8);
    struct obs_video_info_abi ovi;
    memset(&ovi, 0, sizeof(ovi));
    ovi.graphics_module = d3d11_path;
    ovi.fps_num = 30;
    ovi.fps_den = 1;
    ovi.base_width = 1280;
    ovi.base_height = 720;
    ovi.output_width = 1280;
    ovi.output_height = 720;
    ovi.output_format = 2; // VIDEO_FORMAT_NV12
    ovi.adapter = 0;
    ovi.gpu_conversion = true;
    ovi.colorspace = 2;    // VIDEO_CS_709
    ovi.range = 1;         // VIDEO_RANGE_PARTIAL
    ovi.scale_type = 2;    // OBS_SCALE_BICUBIC

    int vrc = g_fn_reset_video(&ovi);
    if (vrc != 0) {
        char msg[128];
        snprintf(msg, sizeof(msg), "obs_reset_video failed (code %d).", vrc);
        teardown_locked(started_here);
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, msg);
        return 0;
    }
    if (g_fn_set_video_levels) {
        g_fn_set_video_levels(300.0f, 1000.0f);
    }

    bool audio_ok = false;
    if (g_fn_reset_audio2) {
        struct obs_audio_info2_abi oai2 = { 48000, 2, 200, false };
        audio_ok = g_fn_reset_audio2(&oai2);
    } else {
        struct obs_audio_info_abi oai = { 48000, 2 };
        audio_ok = g_fn_reset_audio(&oai);
    }
    if (!audio_ok) {
        teardown_locked(started_here);
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "OBS 48kHz audio initialization failed.");
        return 0;
    }

    stage_probe_helpers();
    load_safe_core_modules(obs_root_utf8);
    cleanup_probe_helpers();
    register_offline_rtmp_service_locked();

    g_video_w = 1280;
    g_video_h = 720;
    g_video_fps = 30;
    g_media_scene = g_fn_scene_create("Producer Media Stack");
    if (!g_media_scene) {
        teardown_locked(started_here);
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "obs_scene_create(media) failed.");
        return 0;
    }

    struct live_scene_entry *sc0 = &g_scenes[0];
    memset(sc0, 0, sizeof(*sc0));
    strncpy(sc0->name, "Main Scene", sizeof(sc0->name) - 1);
    sc0->scene = g_fn_scene_create("Main Scene");
    if (!sc0->scene) {
        teardown_locked(started_here);
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "obs_scene_create failed.");
        return 0;
    }

    // Warm studio dusk slate (ABGR 0xFF42322A -> R=0x2A, G=0x32, B=0x42)
    void *cfg = g_fn_data_from_json("{\"color\":4282528298,\"width\":1280,\"height\":720}");
    if (cfg) {
        sc0->color_src = g_fn_source_create("color_source_v3", "Producer Slate 0", cfg, NULL);
        if (!sc0->color_src) {
            sc0->color_src = g_fn_source_create("color_source", "Producer Slate 0", cfg, NULL);
        }
        g_fn_data_release(cfg);
    }
    if (sc0->color_src) {
        g_fn_scene_add(sc0->scene, sc0->color_src);
    }
    sc0->media_item = g_fn_scene_add(sc0->scene, g_fn_scene_get_source(g_media_scene));
    g_scene_count = 1;
    g_active_scene_idx = 0;
    g_scene = sc0->scene;
    g_color_src = sc0->color_src;

    g_transition = g_fn_source_create("fade_transition", "Producer Transition", NULL, NULL);
    if (!g_transition) {
        g_transition = g_fn_source_create("cut_transition", "Producer Transition", NULL, NULL);
        strncpy(g_transition_kind, "cut_transition", sizeof(g_transition_kind) - 1);
    } else {
        strncpy(g_transition_kind, "fade_transition", sizeof(g_transition_kind) - 1);
    }
    g_transition_ms = 300;
    if (g_transition && g_fn_trans_set) {
        g_fn_trans_set(g_transition, g_fn_scene_get_source(sc0->scene));
        g_fn_set_output_source(0, g_transition);
    } else {
        g_fn_set_output_source(0, g_fn_scene_get_source(sc0->scene));
    }
    if (g_fn_cpu_start) {
        g_cpu_info = g_fn_cpu_start();
    }

    struct video_scale_info_abi vsi;
    memset(&vsi, 0, sizeof(vsi));
    vsi.format = 6;     // VIDEO_FORMAT_RGBA
    vsi.width = LIVE_W;
    vsi.height = LIVE_H;
    vsi.range = 2;      // VIDEO_RANGE_FULL
    vsi.colorspace = 2; // VIDEO_CS_709
    g_fn_add_raw_video_cb(&vsi, raw_video_cb, NULL);
    g_raw_cb_added = true;

    g_active = true;
    g_has_frame = false;
    g_frame_seq = 0;
    g_last_qpc = 0;
    g_delta_count = 0;
    g_delta_pos = 0;
    g_fps = 30.0;
    g_p99_ms = g_fn_frame_time ? ((double)g_fn_frame_time() / 1000000.0) : 0.0;
    g_last_meter_ms = GetTickCount64();
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_stream_slot_is_owned(
    int32_t slot_active,
    int32_t has_output,
    int32_t obs_output_active
) {
    (void)obs_output_active;
    return (slot_active != 0 && has_output != 0) ? 1 : 0;
}

int32_t producer_obs_stream_slot_is_active(
    int32_t slot_active,
    int32_t has_output,
    int32_t obs_output_active
) {
    return (slot_active != 0 && has_output != 0 && obs_output_active != 0) ? 1 : 0;
}

int32_t producer_obs_stream_slot_owned(int32_t slot_idx) {
    ensure_lock();
    if (slot_idx < 0 || slot_idx >= MAX_STREAM_SLOTS) return 0;
    struct rtmp_dest_slot *slot = &g_stream_slots[slot_idx];
    EnterCriticalSection(&g_lock);
    int32_t owned = producer_obs_stream_slot_is_owned(slot->active ? 1 : 0, slot->output ? 1 : 0, 0);
    LeaveCriticalSection(&g_lock);
    return owned;
}

int32_t producer_obs_stop_should_release(
    int32_t still_active,
    int32_t has_signals,
    int32_t stop_received,
    int32_t force_teardown
) {
    if (force_teardown != 0) return 1;
    if (still_active != 0) return 0;
    if (has_signals != 0 && stop_received == 0) return 0;
    return 1;
}

int32_t producer_obs_live_config_dir(
    uint8_t *buf,
    size_t cap,
    uint32_t *out_len
) {
    ensure_lock();
    if (out_len) *out_len = 0;
    EnterCriticalSection(&g_lock);
    if (g_obs_config_dir_w[0] == L'\0') {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    char utf8[4096];
    int n = WideCharToMultiByte(CP_UTF8, 0, g_obs_config_dir_w, -1, utf8, (int)sizeof(utf8), NULL, NULL);
    LeaveCriticalSection(&g_lock);
    if (n <= 1) return 0;
    size_t len = (size_t)(n - 1);
    if (buf && cap > 0) {
        size_t copy_len = len < cap ? len : cap;
        memcpy(buf, utf8, copy_len);
        if (out_len) *out_len = (uint32_t)copy_len;
    } else if (out_len) {
        *out_len = (uint32_t)len;
    }
    return 1;
}

static bool stop_recording_impl(bool force_teardown, uint8_t *err_buf, size_t err_cap, uint32_t *out_err_len) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    void *output = NULL;
    void *venc = NULL;
    void *aenc = NULL;
    void *signals = NULL;
    obs_output_stop_fn fn_stop = NULL;
    obs_output_active_fn fn_active = NULL;
    obs_output_force_stop_fn fn_force = NULL;

    EnterCriticalSection(&g_lock);
    if (!g_recording || !g_output) {
        LeaveCriticalSection(&g_lock);
        return true;
    }
    output = g_output;
    venc = g_venc;
    aenc = g_aenc;
    signals = g_rec_signals;
    fn_stop = g_fn_output_stop;
    fn_active = g_fn_output_active;
    fn_force = g_fn_output_force_stop;
    obs_output_get_last_error_fn fn_last_err = g_fn_output_last_error;
    obs_output_release_fn fn_out_rel = g_fn_output_release;
    obs_encoder_release_fn fn_enc_rel = g_fn_enc_release;
    signal_handler_disconnect_fn fn_sig_disc = g_fn_sig_disconnect;
    obs_wait_for_destroy_queue_fn fn_wait = g_fn_wait_destroy;
    LeaveCriticalSection(&g_lock);

    if (fn_stop) fn_stop(output);

    ULONGLONG deadline = GetTickCount64() + 10000u;
    while (fn_active && fn_active(output) && GetTickCount64() < deadline) {
        Sleep(10);
    }
    if (fn_active && fn_active(output)) {
        if (fn_force) fn_force(output);
        ULONGLONG grace = GetTickCount64() + 2000u;
        while (fn_active(output) && GetTickCount64() < grace) {
            Sleep(10);
        }
    }
    ULONGLONG sig_deadline = GetTickCount64() + 500u;
    while (InterlockedCompareExchange(&g_rec_stop_received, 0, 0) == 0 && GetTickCount64() < sig_deadline) {
        Sleep(5);
    }

    int32_t still_active = (fn_active && fn_active(output)) ? 1 : 0;
    int32_t has_sig = (signals && fn_sig_disc) ? 1 : 0;
    int32_t stop_rx = InterlockedCompareExchange(&g_rec_stop_received, 0, 0) != 0 ? 1 : 0;
    if (!producer_obs_stop_should_release(still_active, has_sig, stop_rx, force_teardown ? 1 : 0)) {
        write_err(err_buf, err_cap, out_err_len,
            "Recording stop timed out before OBS confirmed finalization; recording remains active for retry.");
        return false;
    }

    LONG stop_code = InterlockedCompareExchange(&g_rec_stop_code, 0, 0);
    char err_copy[512];
    err_copy[0] = '\0';
    if (stop_code != 0 && fn_last_err) {
        const char *le = fn_last_err(output);
        if (le && le[0] != '\0') {
            snprintf(err_copy, sizeof(err_copy), "Recording stopped with OBS code %ld: %s", (long)stop_code, le);
        } else {
            snprintf(err_copy, sizeof(err_copy), "Recording stopped with OBS code %ld.", (long)stop_code);
        }
    }

    if (signals && fn_sig_disc) {
        fn_sig_disc(signals, "stop", rec_stopped_cb, NULL);
    }
    if (fn_out_rel) fn_out_rel(output);
    if (fn_wait) fn_wait();
    if (venc && fn_enc_rel) fn_enc_rel(venc);
    if (aenc && fn_enc_rel) fn_enc_rel(aenc);
    if (fn_wait) fn_wait();

    EnterCriticalSection(&g_lock);
    g_output = NULL;
    g_venc = NULL;
    g_aenc = NULL;
    g_rec_signals = NULL;
    g_recording = false;
    cleanup_mux_helper_if_idle();
    LeaveCriticalSection(&g_lock);

    if (stop_code != 0) {
        write_err(err_buf, err_cap, out_err_len, err_copy);
        return false;
    }
    return true;
}

struct stream_stop_ops {
    obs_output_stop_fn fn_stop;
    obs_output_force_stop_fn fn_force;
    obs_output_active_fn fn_active;
    obs_output_release_fn fn_out_rel;
    obs_service_release_fn fn_svc_rel;
    obs_encoder_release_fn fn_enc_rel;
    signal_handler_disconnect_fn fn_sig_disc;
    obs_wait_for_destroy_queue_fn fn_wait;
    uint32_t stop_timeout_ms;
    uint32_t force_timeout_ms;
    uint32_t sig_timeout_ms;
};

static bool stop_stream_slot_core(
    struct rtmp_dest_slot *slot,
    int32_t slot_idx,
    bool force_teardown,
    const struct stream_stop_ops *ops,
    bool take_lock,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    if (out_err_len) *out_err_len = 0;
    if (!slot || !ops) {
        write_err(err_buf, err_cap, out_err_len, "Invalid stream slot.");
        return false;
    }

    if (take_lock) EnterCriticalSection(&g_lock);
    if (!slot->active || !slot->output) {
        if (take_lock) LeaveCriticalSection(&g_lock);
        return true;
    }
    void *output = slot->output;
    void *svc = slot->svc;
    void *venc = slot->venc;
    void *aenc = slot->aenc;
    void *signals = slot->signals;
    if (take_lock) LeaveCriticalSection(&g_lock);

    if (ops->fn_stop) ops->fn_stop(output);

    ULONGLONG deadline = GetTickCount64() + ops->stop_timeout_ms;
    while (ops->fn_active && ops->fn_active(output) && GetTickCount64() < deadline) {
        Sleep(10);
    }
    if (ops->fn_active && ops->fn_active(output)) {
        if (ops->fn_force) ops->fn_force(output);
        ULONGLONG grace = GetTickCount64() + ops->force_timeout_ms;
        while (ops->fn_active(output) && GetTickCount64() < grace) {
            Sleep(10);
        }
    }
    ULONGLONG sig_deadline = GetTickCount64() + ops->sig_timeout_ms;
    while (InterlockedCompareExchange(&slot->stop_received, 0, 0) == 0 && GetTickCount64() < sig_deadline) {
        Sleep(5);
    }

    int32_t still_active = (ops->fn_active && ops->fn_active(output)) ? 1 : 0;
    int32_t has_sig = (signals && ops->fn_sig_disc) ? 1 : 0;
    int32_t stop_rx = InterlockedCompareExchange(&slot->stop_received, 0, 0) != 0 ? 1 : 0;
    if (!producer_obs_stop_should_release(still_active, has_sig, stop_rx, force_teardown ? 1 : 0)) {
        write_err(err_buf, err_cap, out_err_len,
            "Stream stop timed out before OBS confirmed finalization; slot remains active for retry.");
        return false;
    }

    LONG stop_code = InterlockedCompareExchange(&slot->stop_code, 0, 0);

    if (signals && ops->fn_sig_disc) {
        ops->fn_sig_disc(signals, "stop", stream_stopped_cb, slot);
    }
    if (ops->fn_out_rel) ops->fn_out_rel(output);
    if (ops->fn_wait) ops->fn_wait();
    if (svc && ops->fn_svc_rel) ops->fn_svc_rel(svc);
    if (venc && ops->fn_enc_rel) ops->fn_enc_rel(venc);
    if (aenc && ops->fn_enc_rel) ops->fn_enc_rel(aenc);
    if (ops->fn_wait) ops->fn_wait();

    if (take_lock) EnterCriticalSection(&g_lock);
    slot->output = NULL;
    slot->svc = NULL;
    slot->venc = NULL;
    slot->aenc = NULL;
    slot->signals = NULL;
    slot->active = false;
    if (take_lock) LeaveCriticalSection(&g_lock);

    if (stop_code != 0) {
        char err_copy[256];
        snprintf(err_copy, sizeof(err_copy),
            "Stream slot %d stopped with OBS error code %ld.",
            (int)slot_idx, (long)stop_code);
        write_err(err_buf, err_cap, out_err_len, err_copy);
        return false;
    }
    return true;
}

static bool stop_stream_slot_impl(int32_t slot_idx, bool force_teardown, uint8_t *err_buf, size_t err_cap, uint32_t *out_err_len) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    if (slot_idx < 0 || slot_idx >= MAX_STREAM_SLOTS) {
        write_err(err_buf, err_cap, out_err_len, "Invalid stream slot index.");
        return false;
    }
    EnterCriticalSection(&g_lock);
    struct stream_stop_ops ops;
    ops.fn_stop = g_fn_output_stop;
    ops.fn_force = g_fn_output_force_stop;
    ops.fn_active = g_fn_output_active;
    ops.fn_out_rel = g_fn_output_release;
    ops.fn_svc_rel = g_fn_service_release;
    ops.fn_enc_rel = g_fn_enc_release;
    ops.fn_sig_disc = g_fn_sig_disconnect;
    ops.fn_wait = g_fn_wait_destroy;
    ops.stop_timeout_ms = 4000u;
    ops.force_timeout_ms = 2000u;
    ops.sig_timeout_ms = 500u;
    LeaveCriticalSection(&g_lock);
    return stop_stream_slot_core(&g_stream_slots[slot_idx], slot_idx, force_teardown, &ops, true, err_buf, err_cap, out_err_len);
}

struct stream_shutdown_selftest_ctx {
    struct rtmp_dest_slot *slot;
    bool mock_active;
    bool emit_signal;
    int64_t emit_code;
};

static struct stream_shutdown_selftest_ctx *g_selftest_stream_ctx = NULL;

static void selftest_stream_stop(void *output) {
    (void)output;
    if (!g_selftest_stream_ctx) return;
    g_selftest_stream_ctx->mock_active = false;
    if (g_selftest_stream_ctx->emit_signal) {
        record_stream_stop_signal(g_selftest_stream_ctx->slot, g_selftest_stream_ctx->emit_code);
    }
}

static bool selftest_stream_active(const void *output) {
    (void)output;
    return g_selftest_stream_ctx ? g_selftest_stream_ctx->mock_active : false;
}

static void selftest_sig_disconnect(void *sh, const char *sig, signal_cb_t cb, void *data) {
    (void)sh; (void)sig; (void)cb; (void)data;
}

static bool selftest_calldata_fail(const void *data, const char *name, void *out, size_t size) {
    (void)data; (void)name; (void)out; (void)size;
    return false;
}

static bool selftest_calldata_ok_zero(const void *data, const char *name, void *out, size_t size) {
    (void)data; (void)name;
    if (!out || size != sizeof(int64_t)) return false;
    *(int64_t *)out = 0;
    return true;
}

static void selftest_stream_stop_missing_cd(void *output) {
    (void)output;
    if (!g_selftest_stream_ctx) return;
    g_selftest_stream_ctx->mock_active = false;
    stream_stopped_cb(g_selftest_stream_ctx->slot, NULL);
}

int32_t producer_obs_selftest_stream_shutdown(void) {
    struct stream_stop_ops ops;
    memset(&ops, 0, sizeof(ops));
    ops.fn_stop = selftest_stream_stop;
    ops.fn_active = selftest_stream_active;
    ops.fn_sig_disc = selftest_sig_disconnect;
    ops.stop_timeout_ms = 10u;
    ops.force_timeout_ms = 10u;
    ops.sig_timeout_ms = 10u;

    int dummy_out = 1;
    int dummy_sig = 2;
    uint8_t err_buf[257];
    uint32_t err_len = 0;

    // 1. Nonzero shutdown callback releases slot, preserves stop_code, and returns false.
    struct rtmp_dest_slot s1;
    memset(&s1, 0, sizeof(s1));
    s1.output = &dummy_out;
    s1.signals = &dummy_sig;
    s1.active = true;
    struct stream_shutdown_selftest_ctx c1 = { &s1, true, true, -5 };
    g_selftest_stream_ctx = &c1;
    memset(err_buf, 0, sizeof(err_buf));
    bool ok1 = stop_stream_slot_core(&s1, 0, false, &ops, false, err_buf, 256, &err_len);
    g_selftest_stream_ctx = NULL;
    if (ok1 || s1.active || s1.output != NULL || s1.stop_code != -5 || strstr((const char *)err_buf, "-5") == NULL) {
        return -1;
    }

    // 2. Clean shutdown callback returns true, empty error, releases slot, stop_code == 0.
    struct rtmp_dest_slot s2;
    memset(&s2, 0, sizeof(s2));
    s2.output = &dummy_out;
    s2.signals = &dummy_sig;
    s2.active = true;
    struct stream_shutdown_selftest_ctx c2 = { &s2, true, true, 0 };
    g_selftest_stream_ctx = &c2;
    memset(err_buf, 0, sizeof(err_buf));
    err_len = 99;
    bool ok2 = stop_stream_slot_core(&s2, 1, false, &ops, false, err_buf, 256, &err_len);
    g_selftest_stream_ctx = NULL;
    if (!ok2 || err_len != 0 || s2.active || s2.output != NULL || s2.stop_code != 0) {
        return -2;
    }

    // 3. Timeout without stop callback retains ownership while inactive reports not-live.
    struct rtmp_dest_slot s3;
    memset(&s3, 0, sizeof(s3));
    s3.output = &dummy_out;
    s3.signals = &dummy_sig;
    s3.active = true;
    struct stream_shutdown_selftest_ctx c3 = { &s3, true, false, 0 };
    g_selftest_stream_ctx = &c3;
    memset(err_buf, 0, sizeof(err_buf));
    bool ok3 = stop_stream_slot_core(&s3, 0, false, &ops, false, err_buf, 256, &err_len);
    g_selftest_stream_ctx = NULL;
    if (ok3 || !s3.active || s3.output == NULL
        || producer_obs_stream_slot_is_owned(1, 1, 0) != 1
        || producer_obs_stream_slot_is_active(1, 1, 0) != 0) {
        return -3;
    }

    // 4. Retry cleanup after late disconnect reports -5 and releases ownership.
    record_stream_stop_signal(&s3, -5);
    g_selftest_stream_ctx = &c3;
    memset(err_buf, 0, sizeof(err_buf));
    bool ok4 = stop_stream_slot_core(&s3, 0, false, &ops, false, err_buf, 256, &err_len);
    g_selftest_stream_ctx = NULL;
    if (ok4 || s3.active || s3.output != NULL || s3.stop_code != -5 || strstr((const char *)err_buf, "-5") == NULL) {
        return -4;
    }

    // 5. Missing/undecodable stop callback data must fail with -4 rather than defaulting to success (0).
    if (decode_obs_stop_code(NULL, &dummy_sig) != -4
        || decode_obs_stop_code(selftest_calldata_ok_zero, NULL) != -4
        || decode_obs_stop_code(selftest_calldata_fail, &dummy_sig) != -4
        || decode_obs_stop_code(selftest_calldata_ok_zero, &dummy_sig) != 0) {
        return -5;
    }
    struct stream_stop_ops ops5 = ops;
    ops5.fn_stop = selftest_stream_stop_missing_cd;
    struct rtmp_dest_slot s5;
    memset(&s5, 0, sizeof(s5));
    s5.output = &dummy_out;
    s5.signals = &dummy_sig;
    s5.active = true;
    struct stream_shutdown_selftest_ctx c5 = { &s5, true, false, 0 };
    g_selftest_stream_ctx = &c5;
    memset(err_buf, 0, sizeof(err_buf));
    bool ok5 = stop_stream_slot_core(&s5, 0, false, &ops5, false, err_buf, 256, &err_len);
    g_selftest_stream_ctx = NULL;
    if (ok5 || s5.active || s5.output != NULL || s5.stop_code != -4 || strstr((const char *)err_buf, "-4") == NULL) {
        return -5;
    }

    return 1;
}

int32_t producer_obs_stream_stop_all(void) {
    uint8_t dummy[128];
    uint32_t dummy_len = 0;
    bool all_ok = true;
    for (int32_t i = 0; i < MAX_STREAM_SLOTS; i++) {
        if (!stop_stream_slot_impl(i, false, dummy, sizeof(dummy), &dummy_len)) {
            all_ok = false;
        }
    }
    return all_ok ? 1 : 0;
}

static bool stop_replay_impl(bool force_teardown, uint8_t *err_buf, size_t err_cap, uint32_t *out_err_len) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    EnterCriticalSection(&g_lock);
    if (!g_replay_active || !g_replay_out) {
        LeaveCriticalSection(&g_lock);
        return true;
    }
    void *output = g_replay_out;
    void *venc = g_replay_venc;
    void *aenc = g_replay_aenc;
    obs_output_stop_fn fn_stop = g_fn_output_stop;
    obs_output_force_stop_fn fn_force = g_fn_output_force_stop;
    obs_output_active_fn fn_active = g_fn_output_active;
    obs_output_release_fn fn_out_rel = g_fn_output_release;
    obs_encoder_release_fn fn_enc_rel = g_fn_enc_release;
    obs_wait_for_destroy_queue_fn fn_wait = g_fn_wait_destroy;
    LeaveCriticalSection(&g_lock);

    if (fn_stop) fn_stop(output);

    ULONGLONG deadline = GetTickCount64() + 6000u;
    while (fn_active && fn_active(output) && GetTickCount64() < deadline) {
        Sleep(10);
    }
    if (fn_active && fn_active(output)) {
        if (fn_force) fn_force(output);
        ULONGLONG grace = GetTickCount64() + 2000u;
        while (fn_active(output) && GetTickCount64() < grace) {
            Sleep(10);
        }
    }

    int32_t still_active = (fn_active && fn_active(output)) ? 1 : 0;
    if (!producer_obs_stop_should_release(still_active, 0, 1, force_teardown ? 1 : 0)) {
        write_err(err_buf, err_cap, out_err_len,
            "Replay buffer stop timed out before OBS confirmed finalization; replay buffer remains active for retry.");
        return false;
    }

    if (fn_out_rel) fn_out_rel(output);
    if (fn_wait) fn_wait();
    if (venc && fn_enc_rel) fn_enc_rel(venc);
    if (aenc && fn_enc_rel) fn_enc_rel(aenc);
    if (fn_wait) fn_wait();

    EnterCriticalSection(&g_lock);
    g_replay_out = NULL;
    g_replay_venc = NULL;
    g_replay_aenc = NULL;
    g_replay_active = false;
    cleanup_mux_helper_if_idle();
    LeaveCriticalSection(&g_lock);
    return true;
}

int32_t producer_obs_live_stop(void) {
    ensure_lock();
    uint8_t dummy[64];
    uint32_t dummy_len = 0;
    stop_recording_impl(true, dummy, sizeof(dummy), &dummy_len);
    for (int32_t i = 0; i < MAX_STREAM_SLOTS; i++) {
        stop_stream_slot_impl(i, true, dummy, sizeof(dummy), &dummy_len);
    }
    stop_replay_impl(true, dummy, sizeof(dummy), &dummy_len);

    EnterCriticalSection(&g_lock);
    if (!g_active && !g_obs_mod) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    teardown_locked(true);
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

uint64_t producer_obs_live_frame_seq(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    uint64_t seq = g_frame_seq;
    LeaveCriticalSection(&g_lock);
    return seq;
}

int32_t producer_obs_live_set_color(uint32_t abgr) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_active || !g_color_src || !g_fn_data_from_json || !g_fn_source_update) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    char json_buf[128];
    snprintf(json_buf, sizeof(json_buf), "{\"color\":%u,\"width\":%u,\"height\":%u}", abgr, g_video_w, g_video_h);
    void *cfg = g_fn_data_from_json(json_buf);
    if (cfg) {
        g_fn_source_update(g_color_src, cfg);
        g_fn_data_release(cfg);
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

static bool ensure_mux_helper_beside_exe(void) {
    wchar_t exe_w[2049];
    DWORD len = GetModuleFileNameW(NULL, exe_w, 2048);
    if (len == 0 || len >= 2048) return false;
    wchar_t *sep = wcsrchr(exe_w, L'\\');
    if (!sep) return false;
    *(sep + 1) = L'\0';

    wchar_t dst_w[2049];
    swprintf(dst_w, 2048, L"%sobs-ffmpeg-mux.exe", exe_w);
    if (GetFileAttributesW(dst_w) != INVALID_FILE_ATTRIBUTES) {
        return true;
    }
    wchar_t src_w[2049];
    swprintf(src_w, 2048, L"%s\\obs-ffmpeg-mux.exe", g_obs_dir_w);
    if (GetFileAttributesW(src_w) == INVALID_FILE_ATTRIBUTES) {
        return false;
    }
    if (!CopyFileW(src_w, dst_w, TRUE)) {
        return false;
    }
    wcsncpy(g_copied_mux_path_w, dst_w, 2048);
    g_copied_mux_path_w[2048] = L'\0';
    g_copied_mux_helper = true;
    return true;
}

int32_t producer_obs_record_start(
    const uint8_t *path_ptr,
    size_t path_len,
    const uint8_t *enc_ptr,
    size_t enc_len,
    uint32_t bitrate_kbps,
    uint8_t *used_enc_buf,
    size_t used_enc_cap,
    uint32_t *out_used_enc_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    if (out_used_enc_len) *out_used_enc_len = 0;

    if (!path_ptr || path_len == 0 || path_len > 2048) {
        write_err(err_buf, err_cap, out_err_len, "Invalid recording output path.");
        return 0;
    }

    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before recording.");
        return 0;
    }
    if (g_recording) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "A live OBS recording is already active.");
        return 0;
    }
    char out_path[2049];
    memcpy(out_path, path_ptr, path_len);
    out_path[path_len] = '\0';
    wchar_t out_path_w[2049];
    if (MultiByteToWideChar(CP_UTF8, 0, out_path, -1, out_path_w, 2049) > 0) {
        DWORD attrs = GetFileAttributesW(out_path_w);
        if (attrs != INVALID_FILE_ATTRIBUTES) {
            LeaveCriticalSection(&g_lock);
            write_err(err_buf, err_cap, out_err_len,
                "Recording destination already exists; refusing to overwrite existing media.");
            return 0;
        }
    }
    if (!ensure_mux_helper_beside_exe()) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "obs-ffmpeg-mux.exe helper is unavailable.");
        return 0;
    }

    char esc_path[4200];
    json_escape_path(out_path, esc_path, sizeof(esc_path));

    char req_enc[64];
    req_enc[0] = '\0';
    if (enc_ptr && enc_len > 0 && enc_len < sizeof(req_enc)) {
        memcpy(req_enc, enc_ptr, enc_len);
        req_enc[enc_len] = '\0';
    }

    char out_json[4400];
    snprintf(out_json, sizeof(out_json), "{\"path\":\"%s\",\"allow_overwrite\":false}", esc_path);

    uint32_t kbps = bitrate_kbps >= 500 ? bitrate_kbps : 6000;
    char venc_json[256];
    snprintf(venc_json, sizeof(venc_json),
        "{\"rate_control\":\"CBR\",\"bitrate\":%u,\"keyint_sec\":2}", kbps);

    const char *candidates[6];
    size_t n_cand = 0;
    if (req_enc[0] == '\0' || strcmp(req_enc, "auto") == 0) {
        candidates[n_cand++] = "h264_texture_amf";
        candidates[n_cand++] = "amd_amf_h264";
        candidates[n_cand++] = "jim_nvenc";
        candidates[n_cand++] = "obs_nvenc_h264_tex";
        candidates[n_cand++] = "obs_nvenc_h264";
        candidates[n_cand++] = "obs_x264";
    } else if (strcmp(req_enc, "jim_nvenc") == 0) {
        candidates[n_cand++] = "jim_nvenc";
        candidates[n_cand++] = "obs_nvenc_h264_tex";
        candidates[n_cand++] = "obs_nvenc_h264";
        candidates[n_cand++] = "h264_texture_amf";
        candidates[n_cand++] = "amd_amf_h264";
        candidates[n_cand++] = "obs_x264";
    } else if (strcmp(req_enc, "amd_amf_h264") == 0) {
        candidates[n_cand++] = "h264_texture_amf";
        candidates[n_cand++] = "amd_amf_h264";
        candidates[n_cand++] = "obs_x264";
    } else {
        candidates[n_cand++] = req_enc;
        candidates[n_cand++] = "obs_x264";
    }

    if (!encoder_type_exists("ffmpeg_aac")) {
        cleanup_mux_helper();
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "ffmpeg_aac audio encoder is not registered.");
        return 0;
    }

    char last_msg[512];
    snprintf(last_msg, sizeof(last_msg), "No H.264 video encoder available (AMF/NVENC/x264).");
    void *output = NULL;
    void *venc = NULL;
    void *aenc = NULL;
    void *signals = NULL;
    const char *chosen_enc = "";
    bool started = false;

    for (size_t i = 0; i < n_cand; i++) {
        if (!encoder_type_exists(candidates[i])) continue;

        void *out_cfg = g_fn_data_from_json(out_json);
        if (!out_cfg) {
            snprintf(last_msg, sizeof(last_msg), "Failed to construct ffmpeg_muxer settings.");
            continue;
        }
        output = g_fn_output_create("ffmpeg_muxer", "Producer Live Recording", out_cfg, NULL);
        g_fn_data_release(out_cfg);
        if (!output) {
            snprintf(last_msg, sizeof(last_msg), "ffmpeg_muxer output unavailable.");
            continue;
        }

        void *venc_cfg = g_fn_data_from_json(venc_json);
        venc = g_fn_venc_create(candidates[i], "Producer Live Video", venc_cfg, NULL);
        if (venc_cfg) g_fn_data_release(venc_cfg);
        if (!venc) {
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL;
            snprintf(last_msg, sizeof(last_msg), "Encoder %s failed to create.", candidates[i]);
            continue;
        }

        void *aenc_cfg = g_fn_data_from_json("{\"bitrate\":192}");
        aenc = g_fn_aenc_create("ffmpeg_aac", "Producer Live Audio", aenc_cfg, 0, NULL);
        if (aenc_cfg) g_fn_data_release(aenc_cfg);
        if (!aenc) {
            g_fn_enc_release(venc);
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL; venc = NULL;
            snprintf(last_msg, sizeof(last_msg), "ffmpeg_aac audio encoder unavailable.");
            continue;
        }

        g_fn_enc_set_video(venc, g_fn_get_video());
        g_fn_enc_set_audio(aenc, g_fn_get_audio());
        g_fn_output_set_venc(output, venc);
        g_fn_output_set_aenc(output, aenc, 0);

        InterlockedExchange(&g_rec_stop_received, 0);
        InterlockedExchange(&g_rec_stop_code, 0);
        signals = g_fn_output_signals ? g_fn_output_signals(output) : NULL;
        if (signals && g_fn_sig_connect) {
            g_fn_sig_connect(signals, "stop", rec_stopped_cb, NULL);
        }

        if (g_fn_output_start(output)) {
            chosen_enc = candidates[i];
            started = true;
            break;
        }

        const char *le = g_fn_output_last_error ? g_fn_output_last_error(output) : NULL;
        snprintf(last_msg, sizeof(last_msg), "obs_output_start(%s) failed: %s",
            candidates[i], (le && le[0]) ? le : "unknown error");
        if (signals && g_fn_sig_disconnect) {
            g_fn_sig_disconnect(signals, "stop", rec_stopped_cb, NULL);
        }
        g_fn_output_release(output);
        g_fn_wait_destroy();
        g_fn_enc_release(venc);
        g_fn_enc_release(aenc);
        g_fn_wait_destroy();
        output = NULL; venc = NULL; aenc = NULL; signals = NULL;
    }

    if (!started) {
        cleanup_mux_helper();
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, last_msg);
        return 0;
    }

    g_output = output;
    g_venc = venc;
    g_aenc = aenc;
    g_rec_signals = signals;
    g_recording = true;
    if (used_enc_buf && used_enc_cap > 0 && out_used_enc_len) {
        size_t n = strlen(chosen_enc);
        if (n > used_enc_cap) n = used_enc_cap;
        memcpy(used_enc_buf, chosen_enc, n);
        *out_used_enc_len = (uint32_t)n;
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_record_stop(
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    return stop_recording_impl(false, err_buf, err_cap, out_err_len) ? 1 : 0;
}

int32_t producer_obs_record_is_active(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    int32_t rec = g_recording ? 1 : 0;
    LeaveCriticalSection(&g_lock);
    return rec;
}

static size_t fill_encoder_candidates(const char *req_enc, const char *candidates[6]) {
    size_t n_cand = 0;
    if (!req_enc || req_enc[0] == '\0' || strcmp(req_enc, "auto") == 0) {
        candidates[n_cand++] = "h264_texture_amf";
        candidates[n_cand++] = "amd_amf_h264";
        candidates[n_cand++] = "jim_nvenc";
        candidates[n_cand++] = "obs_nvenc_h264_tex";
        candidates[n_cand++] = "obs_nvenc_h264";
        candidates[n_cand++] = "obs_x264";
    } else if (strcmp(req_enc, "jim_nvenc") == 0) {
        candidates[n_cand++] = "jim_nvenc";
        candidates[n_cand++] = "obs_nvenc_h264_tex";
        candidates[n_cand++] = "obs_nvenc_h264";
        candidates[n_cand++] = "h264_texture_amf";
        candidates[n_cand++] = "amd_amf_h264";
        candidates[n_cand++] = "obs_x264";
    } else if (strcmp(req_enc, "amd_amf_h264") == 0) {
        candidates[n_cand++] = "h264_texture_amf";
        candidates[n_cand++] = "amd_amf_h264";
        candidates[n_cand++] = "obs_x264";
    } else {
        candidates[n_cand++] = req_enc;
        candidates[n_cand++] = "obs_x264";
    }
    return n_cand;
}

int32_t producer_obs_stream_start_slot(
    int32_t slot_idx,
    const uint8_t *url_ptr,
    size_t url_len,
    const uint8_t *key_ptr,
    size_t key_len,
    const uint8_t *enc_ptr,
    size_t enc_len,
    uint32_t bitrate_kbps,
    uint8_t *used_enc_buf,
    size_t used_enc_cap,
    uint32_t *out_used_enc_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    if (out_used_enc_len) *out_used_enc_len = 0;
    if (slot_idx < 0 || slot_idx >= MAX_STREAM_SLOTS) {
        write_err(err_buf, err_cap, out_err_len, "Invalid stream slot index (0..3).");
        return 0;
    }

    if (!url_ptr || url_len < 8 || url_len >= 1024) {
        write_err(err_buf, err_cap, out_err_len, "Invalid RTMP server URL.");
        return 0;
    }
    if (!key_ptr || key_len == 0 || key_len >= 512) {
        write_err(err_buf, err_cap, out_err_len, "Enter a stream key before starting a live stream.");
        return 0;
    }

    char url_buf[1024];
    char key_buf[512];
    memcpy(url_buf, url_ptr, url_len);
    url_buf[url_len] = '\0';
    memcpy(key_buf, key_ptr, key_len);
    key_buf[key_len] = '\0';

    if (strncmp(url_buf, "rtmp://", 7) != 0 && strncmp(url_buf, "rtmps://", 8) != 0) {
        SecureZeroMemory(key_buf, sizeof(key_buf));
        write_err(err_buf, err_cap, out_err_len, "Server URL must begin with rtmp:// or rtmps://.");
        return 0;
    }

    char req_enc[64];
    req_enc[0] = '\0';
    if (enc_ptr && enc_len > 0 && enc_len < sizeof(req_enc)) {
        memcpy(req_enc, enc_ptr, enc_len);
        req_enc[enc_len] = '\0';
    }

    struct rtmp_dest_slot *slot = &g_stream_slots[slot_idx];
    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(key_buf, sizeof(key_buf));
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before streaming.");
        return 0;
    }
    if (slot->active) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(key_buf, sizeof(key_buf));
        write_err(err_buf, err_cap, out_err_len, "That RTMP destination slot is already active.");
        return 0;
    }
    if (!g_fn_service_create || !g_fn_service_release || !g_fn_output_set_service || !g_fn_reg_service) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(key_buf, sizeof(key_buf));
        write_err(err_buf, err_cap, out_err_len, "OBS service streaming symbols are unavailable.");
        return 0;
    }
    if (!encoder_type_exists("ffmpeg_aac")) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(key_buf, sizeof(key_buf));
        write_err(err_buf, err_cap, out_err_len, "ffmpeg_aac audio encoder is not registered.");
        return 0;
    }

    register_offline_rtmp_service_locked();

    strncpy(g_next_rtmp_url, url_buf, sizeof(g_next_rtmp_url) - 1);
    g_next_rtmp_url[sizeof(g_next_rtmp_url) - 1] = '\0';
    strncpy(g_next_rtmp_key, key_buf, sizeof(g_next_rtmp_key) - 1);
    g_next_rtmp_key[sizeof(g_next_rtmp_key) - 1] = '\0';

    char svc_name[64];
    snprintf(svc_name, sizeof(svc_name), "Producer RTMP Service %d", slot_idx);
    void *svc = g_fn_service_create("producer_rtmp_custom", svc_name, NULL, NULL);
    SecureZeroMemory(g_next_rtmp_url, sizeof(g_next_rtmp_url));
    SecureZeroMemory(g_next_rtmp_key, sizeof(g_next_rtmp_key));
    if (!svc) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(key_buf, sizeof(key_buf));
        write_err(err_buf, err_cap, out_err_len, "Failed to create offline custom RTMP service.");
        return 0;
    }

    uint32_t kbps = bitrate_kbps >= 500 ? bitrate_kbps : 4500;
    char venc_json[256];
    snprintf(venc_json, sizeof(venc_json),
        "{\"rate_control\":\"CBR\",\"bitrate\":%u,\"keyint_sec\":2}", kbps);

    const char *candidates[6];
    size_t n_cand = fill_encoder_candidates(req_enc, candidates);

    char out_name[64];
    char venc_name[64];
    char aenc_name[64];
    snprintf(out_name, sizeof(out_name), "Producer Live Stream %d", slot_idx);
    snprintf(venc_name, sizeof(venc_name), "Producer Stream Video %d", slot_idx);
    snprintf(aenc_name, sizeof(aenc_name), "Producer Stream Audio %d", slot_idx);

    char last_msg[512];
    snprintf(last_msg, sizeof(last_msg), "No H.264 encoder available for RTMP output (AMF/NVENC/x264).");
    void *output = NULL;
    void *venc = NULL;
    void *aenc = NULL;
    void *signals = NULL;
    const char *chosen_enc = "";
    bool started = false;

    for (size_t i = 0; i < n_cand; i++) {
        if (!encoder_type_exists(candidates[i])) continue;

        void *out_cfg = g_fn_data_from_json("{\"drop_threshold_ms\":700,\"pframe_drop_threshold_ms\":900,\"dyn_bitrate\":false}");
        output = g_fn_output_create("rtmp_output", out_name, out_cfg, NULL);
        if (out_cfg) g_fn_data_release(out_cfg);
        if (!output) {
            snprintf(last_msg, sizeof(last_msg), "rtmp_output unavailable (obs-outputs module missing).");
            break;
        }
        if (g_fn_output_set_reconnect) {
            g_fn_output_set_reconnect(output, 0, 0);
        }
        g_fn_output_set_service(output, svc);

        void *venc_cfg = g_fn_data_from_json(venc_json);
        venc = g_fn_venc_create(candidates[i], venc_name, venc_cfg, NULL);
        if (venc_cfg) g_fn_data_release(venc_cfg);
        if (!venc) {
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL;
            snprintf(last_msg, sizeof(last_msg), "Stream encoder %s failed to create.", candidates[i]);
            continue;
        }

        void *aenc_cfg = g_fn_data_from_json("{\"bitrate\":160}");
        aenc = g_fn_aenc_create("ffmpeg_aac", aenc_name, aenc_cfg, 0, NULL);
        if (aenc_cfg) g_fn_data_release(aenc_cfg);
        if (!aenc) {
            g_fn_enc_release(venc);
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL; venc = NULL;
            snprintf(last_msg, sizeof(last_msg), "ffmpeg_aac stream audio encoder unavailable.");
            continue;
        }

        g_fn_enc_set_video(venc, g_fn_get_video());
        g_fn_enc_set_audio(aenc, g_fn_get_audio());
        g_fn_output_set_venc(output, venc);
        g_fn_output_set_aenc(output, aenc, 0);

        InterlockedExchange(&slot->stop_received, 0);
        InterlockedExchange(&slot->stop_code, 0);
        signals = g_fn_output_signals ? g_fn_output_signals(output) : NULL;
        if (signals && g_fn_sig_connect) {
            g_fn_sig_connect(signals, "stop", stream_stopped_cb, slot);
        }

        if (g_fn_output_start(output)) {
            chosen_enc = candidates[i];
            started = true;
            break;
        }

        const char *le = g_fn_output_last_error ? g_fn_output_last_error(output) : NULL;
        snprintf(last_msg, sizeof(last_msg), "rtmp_output start(%s) failed: %s",
            candidates[i], (le && le[0]) ? le : "unknown error");
        redact_secret_inplace(last_msg, key_buf);
        if (signals && g_fn_sig_disconnect) {
            g_fn_sig_disconnect(signals, "stop", stream_stopped_cb, slot);
        }
        g_fn_output_release(output);
        g_fn_wait_destroy();
        g_fn_enc_release(venc);
        g_fn_enc_release(aenc);
        g_fn_wait_destroy();
        output = NULL; venc = NULL; aenc = NULL; signals = NULL;
    }

    if (!started) {
        g_fn_service_release(svc);
        g_fn_wait_destroy();
        LeaveCriticalSection(&g_lock);
        redact_secret_inplace(last_msg, key_buf);
        SecureZeroMemory(key_buf, sizeof(key_buf));
        write_err(err_buf, err_cap, out_err_len, last_msg);
        return 0;
    }

    slot->output = output;
    slot->svc = svc;
    slot->venc = venc;
    slot->aenc = aenc;
    slot->signals = signals;
    slot->active = true;
    if (used_enc_buf && used_enc_cap > 0 && out_used_enc_len) {
        size_t n = strlen(chosen_enc);
        if (n > used_enc_cap) n = used_enc_cap;
        memcpy(used_enc_buf, chosen_enc, n);
        *out_used_enc_len = (uint32_t)n;
    }
    LeaveCriticalSection(&g_lock);
    SecureZeroMemory(key_buf, sizeof(key_buf));
    return 1;
}

int32_t producer_obs_stream_start(
    const uint8_t *url_ptr,
    size_t url_len,
    const uint8_t *key_ptr,
    size_t key_len,
    const uint8_t *enc_ptr,
    size_t enc_len,
    uint32_t bitrate_kbps,
    uint8_t *used_enc_buf,
    size_t used_enc_cap,
    uint32_t *out_used_enc_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    return producer_obs_stream_start_slot(0, url_ptr, url_len, key_ptr, key_len, enc_ptr, enc_len, bitrate_kbps, used_enc_buf, used_enc_cap, out_used_enc_len, err_buf, err_cap, out_err_len);
}

int32_t producer_obs_stream_stop_slot(
    int32_t slot_idx,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    return stop_stream_slot_impl(slot_idx, false, err_buf, err_cap, out_err_len) ? 1 : 0;
}

int32_t producer_obs_stream_stop(
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    return stop_stream_slot_impl(0, false, err_buf, err_cap, out_err_len) ? 1 : 0;
}

int32_t producer_obs_stream_stats_slot(
    int32_t slot_idx,
    int32_t *out_active,
    uint64_t *out_bytes,
    uint32_t *out_frames,
    int32_t *out_dropped,
    float *out_congestion,
    int32_t *out_stop_code
) {
    ensure_lock();
    if (slot_idx < 0 || slot_idx >= MAX_STREAM_SLOTS) return 0;
    struct rtmp_dest_slot *slot = &g_stream_slots[slot_idx];
    EnterCriticalSection(&g_lock);
    int32_t active = 0;
    uint64_t bytes = 0;
    uint32_t frames = 0;
    int32_t dropped = 0;
    float cong = 0.0f;
    if (slot->active && slot->output) {
        int32_t obs_act = (g_fn_output_active && g_fn_output_active(slot->output)) ? 1 : 0;
        active = producer_obs_stream_slot_is_active(slot->active ? 1 : 0, slot->output ? 1 : 0, obs_act);
        if (g_fn_output_total_bytes) bytes = g_fn_output_total_bytes(slot->output);
        if (g_fn_output_total_frames) frames = g_fn_output_total_frames(slot->output);
        if (g_fn_output_frames_dropped) dropped = (int32_t)g_fn_output_frames_dropped(slot->output);
        if (g_fn_output_congestion) cong = g_fn_output_congestion(slot->output);
    }
    int32_t stop_code = (int32_t)InterlockedCompareExchange(&slot->stop_code, 0, 0);
    LeaveCriticalSection(&g_lock);
    if (out_active) *out_active = active;
    if (out_bytes) *out_bytes = bytes;
    if (out_frames) *out_frames = frames;
    if (out_dropped) *out_dropped = dropped;
    if (out_congestion) *out_congestion = cong;
    if (out_stop_code) *out_stop_code = stop_code;
    return 1;
}

int32_t producer_obs_stream_stats(
    int32_t *out_active,
    uint64_t *out_bytes,
    uint32_t *out_frames,
    int32_t *out_dropped,
    float *out_congestion,
    int32_t *out_stop_code
) {
    return producer_obs_stream_stats_slot(0, out_active, out_bytes, out_frames, out_dropped, out_congestion, out_stop_code);
}

int32_t producer_obs_replay_start(
    const uint8_t *dir_ptr,
    size_t dir_len,
    uint32_t max_secs,
    uint32_t max_mb,
    const uint8_t *enc_ptr,
    size_t enc_len,
    uint32_t bitrate_kbps,
    uint8_t *used_enc_buf,
    size_t used_enc_cap,
    uint32_t *out_used_enc_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    if (out_used_enc_len) *out_used_enc_len = 0;

    if (!dir_ptr || dir_len == 0 || dir_len > 2048) {
        write_err(err_buf, err_cap, out_err_len, "Invalid replay output directory.");
        return 0;
    }

    char dir_utf8[2049];
    memcpy(dir_utf8, dir_ptr, dir_len);
    dir_utf8[dir_len] = '\0';
    char esc_dir[4200];
    json_escape_path(dir_utf8, esc_dir, sizeof(esc_dir));

    char req_enc[64];
    req_enc[0] = '\0';
    if (enc_ptr && enc_len > 0 && enc_len < sizeof(req_enc)) {
        memcpy(req_enc, enc_ptr, enc_len);
        req_enc[enc_len] = '\0';
    }

    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before starting replay buffer.");
        return 0;
    }
    if (g_replay_active) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Instant replay buffer is already active.");
        return 0;
    }
    if (!ensure_mux_helper_beside_exe()) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "obs-ffmpeg-mux.exe helper is unavailable.");
        return 0;
    }
    if (!encoder_type_exists("ffmpeg_aac")) {
        cleanup_mux_helper_if_idle();
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "ffmpeg_aac audio encoder is not registered.");
        return 0;
    }

    uint32_t secs = max_secs >= 5 ? max_secs : 20;
    uint32_t mb = max_mb >= 64 ? max_mb : 256;
    char out_json[4600];
    snprintf(out_json, sizeof(out_json),
        "{\"directory\":\"%s\",\"format\":\"Replay %%CCYY-%%MM-%%DD %%hh-%%mm-%%ss\",\"extension\":\"mkv\",\"max_time_sec\":%u,\"max_size_mb\":%u,\"allow_spaces\":true}",
        esc_dir, secs, mb);

    uint32_t kbps = bitrate_kbps >= 500 ? bitrate_kbps : 8000;
    char venc_json[256];
    snprintf(venc_json, sizeof(venc_json),
        "{\"rate_control\":\"CBR\",\"bitrate\":%u,\"keyint_sec\":1}", kbps);

    const char *candidates[6];
    size_t n_cand = fill_encoder_candidates(req_enc, candidates);

    char last_msg[512];
    snprintf(last_msg, sizeof(last_msg), "No H.264 encoder available for replay_buffer.");
    void *output = NULL;
    void *venc = NULL;
    void *aenc = NULL;
    const char *chosen_enc = "";
    bool started = false;

    for (size_t i = 0; i < n_cand; i++) {
        if (!encoder_type_exists(candidates[i])) continue;

        void *out_cfg = g_fn_data_from_json(out_json);
        if (!out_cfg) {
            snprintf(last_msg, sizeof(last_msg), "Failed to construct replay_buffer settings.");
            continue;
        }
        output = g_fn_output_create("replay_buffer", "Producer Replay Buffer", out_cfg, NULL);
        g_fn_data_release(out_cfg);
        if (!output) {
            snprintf(last_msg, sizeof(last_msg), "replay_buffer output unavailable.");
            break;
        }

        void *venc_cfg = g_fn_data_from_json(venc_json);
        venc = g_fn_venc_create(candidates[i], "Producer Replay Video", venc_cfg, NULL);
        if (venc_cfg) g_fn_data_release(venc_cfg);
        if (!venc) {
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL;
            snprintf(last_msg, sizeof(last_msg), "Replay encoder %s failed to create.", candidates[i]);
            continue;
        }

        void *aenc_cfg = g_fn_data_from_json("{\"bitrate\":192}");
        aenc = g_fn_aenc_create("ffmpeg_aac", "Producer Replay Audio", aenc_cfg, 0, NULL);
        if (aenc_cfg) g_fn_data_release(aenc_cfg);
        if (!aenc) {
            g_fn_enc_release(venc);
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL; venc = NULL;
            snprintf(last_msg, sizeof(last_msg), "ffmpeg_aac audio encoder unavailable.");
            continue;
        }

        g_fn_enc_set_video(venc, g_fn_get_video());
        g_fn_enc_set_audio(aenc, g_fn_get_audio());
        g_fn_output_set_venc(output, venc);
        g_fn_output_set_aenc(output, aenc, 0);

        if (g_fn_output_start(output)) {
            chosen_enc = candidates[i];
            started = true;
            break;
        }

        const char *le = g_fn_output_last_error ? g_fn_output_last_error(output) : NULL;
        snprintf(last_msg, sizeof(last_msg), "replay_buffer start(%s) failed: %s",
            candidates[i], (le && le[0]) ? le : "unknown error");
        g_fn_output_release(output);
        g_fn_wait_destroy();
        g_fn_enc_release(venc);
        g_fn_enc_release(aenc);
        g_fn_wait_destroy();
        output = NULL; venc = NULL; aenc = NULL;
    }

    if (!started) {
        cleanup_mux_helper_if_idle();
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, last_msg);
        return 0;
    }

    g_replay_out = output;
    g_replay_venc = venc;
    g_replay_aenc = aenc;
    g_replay_active = true;
    if (used_enc_buf && used_enc_cap > 0 && out_used_enc_len) {
        size_t n = strlen(chosen_enc);
        if (n > used_enc_cap) n = used_enc_cap;
        memcpy(used_enc_buf, chosen_enc, n);
        *out_used_enc_len = (uint32_t)n;
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_replay_save(
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    EnterCriticalSection(&g_lock);
    if (!g_replay_active || !g_replay_out) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Replay buffer is not active.");
        return 0;
    }
    if (!g_fn_output_proc_handler || !g_fn_proc_call) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "OBS proc_handler symbols are unavailable.");
        return 0;
    }
    void *ph = g_fn_output_proc_handler(g_replay_out);
    if (!ph) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "replay_buffer proc_handler unavailable.");
        return 0;
    }
    uint8_t stack[64];
    memset(stack, 0, sizeof(stack));
    calldata_abi_t cd;
    cd.stack = stack;
    cd.size = sizeof(size_t);
    cd.capacity = sizeof(stack);
    cd.fixed = true;
    bool ok = g_fn_proc_call(ph, "save", &cd);
    LeaveCriticalSection(&g_lock);
    if (!ok) {
        write_err(err_buf, err_cap, out_err_len, "replay_buffer save call returned false.");
        return 0;
    }
    return 1;
}

int32_t producer_obs_replay_stop(
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    return stop_replay_impl(false, err_buf, err_cap, out_err_len) ? 1 : 0;
}

int32_t producer_obs_replay_is_active(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    int32_t active = g_replay_active ? 1 : 0;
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

void producer_sleep_ms(uint32_t ms) {
    Sleep(ms);
}

static bool buf_append_raw(char *dst, size_t cap, size_t *pos, const char *s) {
    if (!s) return true;
    size_t n = strlen(s);
    if (*pos + n + 1 >= cap) return false;
    memcpy(dst + *pos, s, n);
    *pos += n;
    dst[*pos] = '\0';
    return true;
}

static bool buf_append_json_str(char *dst, size_t cap, size_t *pos, const char *s) {
    if (!buf_append_raw(dst, cap, pos, "\"")) return false;
    if (s) {
        for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
            unsigned char c = *p;
            if (c == '\\') {
                if (!buf_append_raw(dst, cap, pos, "\\\\")) return false;
            } else if (c == '"') {
                if (!buf_append_raw(dst, cap, pos, "\\\"")) return false;
            } else if (c == '\n') {
                if (!buf_append_raw(dst, cap, pos, "\\n")) return false;
            } else if (c == '\r') {
                if (!buf_append_raw(dst, cap, pos, "\\r")) return false;
            } else if (c == '\t') {
                if (!buf_append_raw(dst, cap, pos, "\\t")) return false;
            } else if (c < 0x20) {
                char u[8];
                snprintf(u, sizeof(u), "\\u%04x", (unsigned)c);
                if (!buf_append_raw(dst, cap, pos, u)) return false;
            } else {
                if (*pos + 2 >= cap) return false;
                dst[(*pos)++] = (char)c;
                dst[*pos] = '\0';
            }
        }
    }
    return buf_append_raw(dst, cap, pos, "\"");
}

static void append_device_array_locked(
    char *dst,
    size_t cap,
    size_t *pos,
    const char *src_kind,
    const char *prop_key
) {
    buf_append_raw(dst, cap, pos, "[");
    if (g_fn_get_src_props && g_fn_props_get && g_fn_props_destroy
        && g_fn_prop_list_count && g_fn_prop_list_name && g_fn_prop_list_str) {
        void *props = g_fn_get_src_props(src_kind);
        if (props) {
            void *list = g_fn_props_get(props, prop_key);
            if (list) {
                size_t count = g_fn_prop_list_count(list);
                bool first = true;
                for (size_t i = 0; i < count; i++) {
                    const char *nm = g_fn_prop_list_name(list, i);
                    const char *id = g_fn_prop_list_str(list, i);
                    if (!id || id[0] == '\0') continue;
                    if (!first && !buf_append_raw(dst, cap, pos, ",")) break;
                    first = false;
                    if (!buf_append_raw(dst, cap, pos, "{\"name\":")) break;
                    if (!buf_append_json_str(dst, cap, pos, nm ? nm : id)) break;
                    if (!buf_append_raw(dst, cap, pos, ",\"id\":")) break;
                    if (!buf_append_json_str(dst, cap, pos, id)) break;
                    if (!buf_append_raw(dst, cap, pos, "}")) break;
                }
            }
            g_fn_props_destroy(props);
        }
    }
    buf_append_raw(dst, cap, pos, "]");
}

int32_t producer_obs_live_list_devices(
    uint8_t *out_json,
    size_t out_cap,
    uint32_t *out_len
) {
    ensure_lock();
    if (out_len) *out_len = 0;
    if (!out_json || out_cap < 64) return 0;

    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    char *buf = (char *)out_json;
    size_t pos = 0;
    buf[0] = '\0';
    buf_append_raw(buf, out_cap, &pos, "{\"cameras\":");
    append_device_array_locked(buf, out_cap, &pos, "dshow_input", "video_device_id");
    buf_append_raw(buf, out_cap, &pos, ",\"microphones\":");
    append_device_array_locked(buf, out_cap, &pos, "wasapi_input_capture", "device_id");
    buf_append_raw(buf, out_cap, &pos, ",\"outputs\":");
    append_device_array_locked(buf, out_cap, &pos, "wasapi_output_capture", "device_id");
    buf_append_raw(buf, out_cap, &pos, ",\"displays\":");
    append_device_array_locked(buf, out_cap, &pos, "monitor_capture", "monitor_id");
    buf_append_raw(buf, out_cap, &pos, ",\"windows\":");
    append_device_array_locked(buf, out_cap, &pos, "window_capture", "window");
    buf_append_raw(buf, out_cap, &pos, ",\"encoders\":[");
    if (g_fn_enum_enc_types) {
        const char *eid = NULL;
        bool first = true;
        for (size_t i = 0; g_fn_enum_enc_types(i, &eid); i++) {
            if (!eid || eid[0] == '\0') continue;
            if (!first && !buf_append_raw(buf, out_cap, &pos, ",")) break;
            first = false;
            if (!buf_append_json_str(buf, out_cap, &pos, eid)) break;
        }
    }
    buf_append_raw(buf, out_cap, &pos, "]}");
    LeaveCriticalSection(&g_lock);
    if (out_len) *out_len = (uint32_t)pos;
    return 1;
}

int32_t producer_obs_live_attach_mic(
    const uint8_t *dev_ptr,
    size_t dev_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    char dev_id[1024];
    size_t copy_len = (dev_ptr && dev_len < sizeof(dev_id)) ? dev_len : 0;
    if (copy_len > 0) memcpy(dev_id, dev_ptr, copy_len);
    dev_id[copy_len] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before attaching a microphone.");
        return 0;
    }

    detach_mic_locked();
    if (strcmp(dev_id, "none") == 0) {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    const char *chosen = dev_id[0] != '\0' ? dev_id : "default";
    char json_buf[2200];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"device_id\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, chosen);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "}");

    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct WASAPI microphone settings.");
        return 0;
    }
    void *src = g_fn_source_create("wasapi_input_capture", "Producer Mic", cfg, NULL);
    g_fn_data_release(cfg);
    if (!src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "WASAPI microphone source unavailable.");
        return 0;
    }

    g_mic_src = src;
    if (g_fn_source_set_muted) g_fn_source_set_muted(g_mic_src, g_mic_muted);
    if (g_fn_set_output_source) g_fn_set_output_source(1, g_mic_src);

    if (g_fn_volmeter_create && g_fn_volmeter_add_cb && g_fn_volmeter_attach) {
        void *vm = g_fn_volmeter_create(2); // OBS_FADER_LOG
        if (vm) {
            g_fn_volmeter_add_cb(vm, mic_volmeter_cb, NULL);
            if (g_fn_volmeter_attach(vm, g_mic_src)) {
                g_mic_volmeter = vm;
                g_mic_volmeter_cb_added = true;
            } else {
                if (g_fn_volmeter_remove_cb) g_fn_volmeter_remove_cb(vm, mic_volmeter_cb, NULL);
                if (g_fn_volmeter_destroy) g_fn_volmeter_destroy(vm);
            }
        }
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_attach_camera(
    const uint8_t *dev_ptr,
    size_t dev_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    char dev_id[1536];
    size_t copy_len = (dev_ptr && dev_len < sizeof(dev_id)) ? dev_len : 0;
    if (copy_len > 0) memcpy(dev_id, dev_ptr, copy_len);
    dev_id[copy_len] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_scene) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before attaching a camera.");
        return 0;
    }

    detach_camera_locked();
    if (dev_id[0] == '\0' || strcmp(dev_id, "none") == 0) {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    char json_buf[3200];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"video_device_id\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, dev_id);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "}");

    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct DirectShow camera settings.");
        return 0;
    }
    void *src = g_fn_source_create("dshow_input", "Producer Camera", cfg, NULL);
    g_fn_data_release(cfg);
    if (!src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "DirectShow camera source unavailable.");
        return 0;
    }

    g_cam_src = src;
    g_cam_item = g_fn_scene_add(g_media_scene ? g_media_scene : g_scene, g_cam_src);
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_mic_muted(int32_t muted) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    g_mic_muted = (muted != 0);
    if (g_mic_src && g_fn_source_set_muted) {
        g_fn_source_set_muted(g_mic_src, g_mic_muted);
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_mic_db(float db) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_mic_src || !g_fn_source_set_vol) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    float gain = (db <= -59.5f) ? 0.0f : powf(10.0f, db / 20.0f);
    if (gain < 0.0f) gain = 0.0f;
    if (gain > 4.0f) gain = 4.0f;
    g_fn_source_set_vol(g_mic_src, gain);
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_attach_display(
    const uint8_t *dev_ptr,
    size_t dev_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    char dev_id[512];
    size_t copy_len = (dev_ptr && dev_len < sizeof(dev_id)) ? dev_len : 0;
    if (copy_len > 0) memcpy(dev_id, dev_ptr, copy_len);
    dev_id[copy_len] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_scene) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before attaching a display.");
        return 0;
    }

    detach_display_locked();
    if (dev_id[0] == '\0' || strcmp(dev_id, "none") == 0) {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    char json_buf[1200];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"monitor_id\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, dev_id);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "}");

    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct display capture settings.");
        return 0;
    }
    void *src = g_fn_source_create("monitor_capture", "Producer Display", cfg, NULL);
    g_fn_data_release(cfg);
    if (!src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Windows Display Capture source unavailable.");
        return 0;
    }

    g_display_src = src;
    g_display_item = g_fn_scene_add(g_media_scene ? g_media_scene : g_scene, g_display_src);
    LeaveCriticalSection(&g_lock);
    return 1;
}

static size_t count_enum_types(obs_enum_types_fn fn) {
    if (!fn) return 0;
    const char *id = NULL;
    size_t n = 0;
    while (fn(n, &id)) n++;
    return n;
}

static bool enum_type_exists(obs_enum_types_fn fn, const char *wanted) {
    if (!fn || !wanted || wanted[0] == '\0') return false;
    const char *id = NULL;
    for (size_t i = 0; fn(i, &id); i++) {
        if (id && strcmp(id, wanted) == 0) return true;
    }
    return false;
}

static const char *normalize_transition_id(const char *raw) {
    if (!raw || raw[0] == '\0') return "fade_transition";
    if (strcmp(raw, "cut_transition") == 0 || strcmp(raw, "Cut") == 0) return "cut_transition";
    if (strcmp(raw, "fade_transition") == 0 || strcmp(raw, "Fade") == 0) return "fade_transition";
    if (strcmp(raw, "fade_to_color_transition") == 0 || strcmp(raw, "Fade to Color") == 0) return "fade_to_color_transition";
    if (strcmp(raw, "swipe_transition") == 0 || strcmp(raw, "Swipe") == 0) return "swipe_transition";
    if (strcmp(raw, "slide_transition") == 0 || strcmp(raw, "Slide") == 0) return "slide_transition";
    if (strcmp(raw, "wipe_transition") == 0 || strcmp(raw, "Luma Wipe") == 0) return "wipe_transition";
    if (strcmp(raw, "luma_wipe_transition") == 0) return "luma_wipe_transition";
    return "fade_transition";
}

int32_t producer_obs_scene_switch(
    const uint8_t *name_ptr,
    size_t name_len,
    uint32_t abgr,
    const uint8_t *trans_ptr,
    size_t trans_len,
    uint32_t duration_ms
) {
    ensure_lock();
    if (!name_ptr || name_len == 0 || name_len >= 128) return 0;
    bool has_non_ws = false;
    for (size_t i = 0; i < name_len; i++) {
        uint8_t c = name_ptr[i];
        if (c < 0x20u) return 0;
        if (c != ' ' && c != '\t') has_non_ws = true;
    }
    if (!has_non_ws) return 0;
    char name_buf[128];
    memcpy(name_buf, name_ptr, name_len);
    name_buf[name_len] = '\0';

    char trans_raw[64];
    size_t tl = (trans_ptr && trans_len < sizeof(trans_raw)) ? trans_len : 0;
    if (tl > 0) memcpy(trans_raw, trans_ptr, tl);
    trans_raw[tl] = '\0';
    const char *trans_id = normalize_transition_id(trans_raw);
    if (duration_ms > 5000) duration_ms = 5000;

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_media_scene || !g_fn_scene_create || !g_fn_scene_get_source) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }

    int target_idx = -1;
    for (int i = 0; i < g_scene_count; i++) {
        if (strcmp(g_scenes[i].name, name_buf) == 0) {
            target_idx = i;
            break;
        }
    }
    if (target_idx < 0) {
        if (g_scene_count < MAX_LIVE_SCENES) {
            target_idx = g_scene_count++;
            memset(&g_scenes[target_idx], 0, sizeof(g_scenes[target_idx]));
        } else {
            target_idx = MAX_LIVE_SCENES - 1;
            if (g_scenes[target_idx].media_item && g_fn_item_remove) {
                g_fn_item_remove(g_scenes[target_idx].media_item);
                g_scenes[target_idx].media_item = NULL;
            }
            if (g_scenes[target_idx].color_src) {
                if (g_fn_source_remove) g_fn_source_remove(g_scenes[target_idx].color_src);
                if (g_fn_source_release) g_fn_source_release(g_scenes[target_idx].color_src);
                g_scenes[target_idx].color_src = NULL;
            }
            if (g_scenes[target_idx].scene && g_fn_scene_release) {
                g_fn_scene_release(g_scenes[target_idx].scene);
                g_scenes[target_idx].scene = NULL;
            }
        }
        struct live_scene_entry *ent = &g_scenes[target_idx];
        strncpy(ent->name, name_buf, sizeof(ent->name) - 1);
        ent->name[sizeof(ent->name) - 1] = '\0';
        ent->scene = g_fn_scene_create(ent->name);
        if (!ent->scene) {
            LeaveCriticalSection(&g_lock);
            return 0;
        }
        char cfg_buf[128];
        snprintf(cfg_buf, sizeof(cfg_buf), "{\"color\":%u,\"width\":%u,\"height\":%u}", abgr, g_video_w, g_video_h);
        void *cfg = g_fn_data_from_json ? g_fn_data_from_json(cfg_buf) : NULL;
        char sname[160];
        snprintf(sname, sizeof(sname), "Producer Slate %d", target_idx);
        if (cfg) {
            ent->color_src = g_fn_source_create("color_source_v3", sname, cfg, NULL);
            if (!ent->color_src) ent->color_src = g_fn_source_create("color_source", sname, cfg, NULL);
            g_fn_data_release(cfg);
        }
        if (ent->color_src) g_fn_scene_add(ent->scene, ent->color_src);
        ent->media_item = g_fn_scene_add(ent->scene, g_fn_scene_get_source(g_media_scene));
    } else if (g_scenes[target_idx].color_src && g_fn_data_from_json && g_fn_source_update) {
        char cfg_buf[128];
        snprintf(cfg_buf, sizeof(cfg_buf), "{\"color\":%u,\"width\":%u,\"height\":%u}", abgr, g_video_w, g_video_h);
        void *cfg = g_fn_data_from_json(cfg_buf);
        if (cfg) {
            g_fn_source_update(g_scenes[target_idx].color_src, cfg);
            g_fn_data_release(cfg);
        }
    }

    struct live_scene_entry *target = &g_scenes[target_idx];
    void *target_src = g_fn_scene_get_source(target->scene);
    void *cur_src = g_scene ? g_fn_scene_get_source(g_scene) : NULL;

    if (!g_transition || strcmp(g_transition_kind, trans_id) != 0) {
        void *nt = g_fn_source_create(trans_id, "Producer Transition", NULL, NULL);
        if (!nt) {
            nt = g_fn_source_create("fade_transition", "Producer Transition", NULL, NULL);
            trans_id = "fade_transition";
        }
        if (nt) {
            if (cur_src && g_fn_trans_set) g_fn_trans_set(nt, cur_src);
            g_fn_set_output_source(0, nt);
            if (g_transition && g_fn_source_release) g_fn_source_release(g_transition);
            g_transition = nt;
            strncpy(g_transition_kind, trans_id, sizeof(g_transition_kind) - 1);
            g_transition_kind[sizeof(g_transition_kind) - 1] = '\0';
        }
    }

    g_transition_ms = duration_ms;
    bool ok = true;
    if (g_transition && g_fn_trans_start) {
        if (strcmp(g_transition_kind, "cut_transition") == 0 || duration_ms == 0) {
            if (g_fn_trans_set) g_fn_trans_set(g_transition, target_src);
        } else {
            ok = g_fn_trans_start(g_transition, OBS_TRANSITION_MODE_AUTO, duration_ms, target_src);
            if (!ok && g_fn_trans_set) {
                g_fn_trans_set(g_transition, target_src);
                ok = true;
            }
        }
        g_fn_set_output_source(0, g_transition);
    } else {
        g_fn_set_output_source(0, target_src);
    }

    g_active_scene_idx = target_idx;
    g_scene = target->scene;
    g_color_src = target->color_src;
    LeaveCriticalSection(&g_lock);
    return ok ? 1 : 0;
}

int32_t producer_obs_live_attach_desktop(
    const uint8_t *dev_ptr,
    size_t dev_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    char dev_id[1024];
    size_t copy_len = (dev_ptr && dev_len < sizeof(dev_id)) ? dev_len : 0;
    if (copy_len > 0) memcpy(dev_id, dev_ptr, copy_len);
    dev_id[copy_len] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before attaching desktop audio.");
        return 0;
    }

    detach_desktop_locked();
    if (strcmp(dev_id, "none") == 0) {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    const char *chosen = dev_id[0] != '\0' ? dev_id : "default";
    char json_buf[2200];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"device_id\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, chosen);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "}");

    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct WASAPI desktop audio settings.");
        return 0;
    }
    void *src = g_fn_source_create("wasapi_output_capture", "Producer Desktop Audio", cfg, NULL);
    g_fn_data_release(cfg);
    if (!src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "WASAPI desktop audio source unavailable.");
        return 0;
    }

    g_desktop_src = src;
    if (g_fn_source_set_muted) g_fn_source_set_muted(g_desktop_src, g_desktop_muted);
    if (g_fn_set_output_source) g_fn_set_output_source(2, g_desktop_src);

    if (g_fn_volmeter_create && g_fn_volmeter_add_cb && g_fn_volmeter_attach) {
        void *vm = g_fn_volmeter_create(2); // OBS_FADER_LOG
        if (vm) {
            g_fn_volmeter_add_cb(vm, desktop_volmeter_cb, NULL);
            if (g_fn_volmeter_attach(vm, g_desktop_src)) {
                g_desktop_volmeter = vm;
                g_desktop_volmeter_cb_added = true;
            } else {
                if (g_fn_volmeter_remove_cb) g_fn_volmeter_remove_cb(vm, desktop_volmeter_cb, NULL);
                if (g_fn_volmeter_destroy) g_fn_volmeter_destroy(vm);
            }
        }
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_desktop_muted(int32_t muted) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    g_desktop_muted = (muted != 0);
    if (g_desktop_src && g_fn_source_set_muted) {
        g_fn_source_set_muted(g_desktop_src, g_desktop_muted);
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_desktop_db(float db) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_desktop_src || !g_fn_source_set_vol) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    float gain = (db <= -59.5f) ? 0.0f : powf(10.0f, db / 20.0f);
    if (gain < 0.0f) gain = 0.0f;
    if (gain > 4.0f) gain = 4.0f;
    g_fn_source_set_vol(g_desktop_src, gain);
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_desktop_db(
    float *out_smooth_db,
    float *out_held_db,
    int32_t *out_clipped
) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_active || !g_desktop_volmeter) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    ULONGLONG now = GetTickCount64();
    if (out_smooth_db) *out_smooth_db = g_desktop_muted ? -60.0f : g_desktop_db;
    if (out_held_db) *out_held_db = g_desktop_muted ? -60.0f : g_desktop_held_db;
    if (out_clipped) *out_clipped = (!g_desktop_muted && now < g_desktop_clip_until_ms) ? 1 : 0;
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_attach_window(
    const uint8_t *win_ptr,
    size_t win_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    char win_id[1024];
    size_t copy_len = (win_ptr && win_len < sizeof(win_id)) ? win_len : 0;
    if (copy_len > 0) memcpy(win_id, win_ptr, copy_len);
    win_id[copy_len] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_media_scene) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before attaching a window.");
        return 0;
    }

    detach_window_locked();
    if (win_id[0] == '\0' || strcmp(win_id, "none") == 0) {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    char json_buf[2200];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"window\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, win_id);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, ",\"capture_mode\":0}");

    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct window capture settings.");
        return 0;
    }
    void *src = g_fn_source_create("window_capture", "Producer Window", cfg, NULL);
    g_fn_data_release(cfg);
    if (!src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Windows Window Capture source unavailable.");
        return 0;
    }
    g_win_src = src;
    g_win_item = g_fn_scene_add(g_media_scene, g_win_src);
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_image(
    const uint8_t *path_ptr,
    size_t path_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    char path_buf[1536];
    size_t pl = (path_ptr && path_len < sizeof(path_buf)) ? path_len : 0;
    if (pl > 0) memcpy(path_buf, path_ptr, pl);
    path_buf[pl] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_media_scene) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before adding an image overlay.");
        return 0;
    }
    detach_image_locked();
    if (path_buf[0] == '\0') {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    char json_buf[2200];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"file\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, path_buf);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "}");
    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct image source settings.");
        return 0;
    }
    void *src = g_fn_source_create("image_source", "Producer Image", cfg, NULL);
    g_fn_data_release(cfg);
    if (!src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "image_source plugin unavailable.");
        return 0;
    }
    g_image_src = src;
    g_image_item = g_fn_scene_add(g_media_scene, g_image_src);
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_media(
    const uint8_t *path_ptr,
    size_t path_len,
    int32_t looping,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    char path_buf[1536];
    size_t pl = (path_ptr && path_len < sizeof(path_buf)) ? path_len : 0;
    if (pl > 0) memcpy(path_buf, path_ptr, pl);
    path_buf[pl] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_media_scene) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before adding a media file.");
        return 0;
    }
    detach_media_locked();
    if (path_buf[0] == '\0') {
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    char json_buf[2200];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"local_file\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, path_buf);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, looping ? ",\"looping\":true,\"is_local_file\":true}" : ",\"looping\":false,\"is_local_file\":true}");
    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct media source settings.");
        return 0;
    }
    void *src = g_fn_source_create("ffmpeg_source", "Producer Media", cfg, NULL);
    g_fn_data_release(cfg);
    if (!src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "ffmpeg_source plugin unavailable.");
        return 0;
    }
    g_media_src = src;
    g_media_item = g_fn_scene_add(g_media_scene, g_media_src);
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_text(
    const uint8_t *text_ptr,
    size_t text_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    char text_buf[512];
    size_t tl = (text_ptr && text_len < sizeof(text_buf)) ? text_len : 0;
    if (tl > 0) memcpy(text_buf, text_ptr, tl);
    text_buf[tl] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_media_scene) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before adding text.");
        return 0;
    }
    if (text_buf[0] == '\0') {
        detach_text_locked();
        LeaveCriticalSection(&g_lock);
        return 1;
    }

    char json_buf[1536];
    size_t jpos = 0;
    json_buf[0] = '\0';
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, "{\"text\":");
    buf_append_json_str(json_buf, sizeof(json_buf), &jpos, text_buf);
    buf_append_raw(json_buf, sizeof(json_buf), &jpos, ",\"font\":{\"face\":\"Segoe UI\",\"size\":48,\"flags\":1},\"color\":4294967295,\"outline\":true,\"outline_color\":4278190080,\"outline_size\":4}");
    void *cfg = g_fn_data_from_json ? g_fn_data_from_json(json_buf) : NULL;
    if (!cfg) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to construct GDI+ text settings.");
        return 0;
    }

    if (g_text_src && g_fn_source_update) {
        g_fn_source_update(g_text_src, cfg);
        g_fn_data_release(cfg);
    } else {
        detach_text_locked();
        void *src = g_fn_source_create("text_gdiplus_v3", "Producer Lower Third", cfg, NULL);
        if (!src) src = g_fn_source_create("text_gdiplus_v2", "Producer Lower Third", cfg, NULL);
        if (!src) src = g_fn_source_create("text_gdiplus", "Producer Lower Third", cfg, NULL);
        g_fn_data_release(cfg);
        if (!src) {
            LeaveCriticalSection(&g_lock);
            write_err(err_buf, err_cap, out_err_len, "text_gdiplus plugin unavailable.");
            return 0;
        }
        g_text_src = src;
        g_text_item = g_fn_scene_add(g_media_scene, g_text_src);
        if (g_text_item && g_fn_item_set_pos) {
            struct vec2_abi pos = { 64.0f, (g_video_h > 140 ? (float)(g_video_h - 130) : 20.0f) };
            g_fn_item_set_pos(g_text_item, &pos);
        }
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_live_set_source_transform(
    const uint8_t *kind_ptr,
    size_t kind_len,
    float x_1920,
    float y_1080,
    float scale_x,
    float scale_y,
    int32_t crop_px,
    int32_t visible
) {
    ensure_lock();
    char kind_buf[64];
    size_t kl = (kind_ptr && kind_len < sizeof(kind_buf)) ? kind_len : 0;
    if (kl > 0) memcpy(kind_buf, kind_ptr, kl);
    kind_buf[kl] = '\0';

    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    void *item = NULL;
    if (strcmp(kind_buf, "camera") == 0) item = g_cam_item;
    else if (strcmp(kind_buf, "display_capture") == 0 || strcmp(kind_buf, "display") == 0) item = g_display_item;
    else if (strcmp(kind_buf, "window_capture") == 0 || strcmp(kind_buf, "window") == 0) item = g_win_item;
    else if (strcmp(kind_buf, "image") == 0) item = g_image_item;
    else if (strcmp(kind_buf, "media") == 0) item = g_media_item;
    else if (strcmp(kind_buf, "text") == 0) item = g_text_item;
    if (!item) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    if (g_fn_item_set_pos) {
        struct vec2_abi pos = { x_1920 * ((float)g_video_w / 1920.0f), y_1080 * ((float)g_video_h / 1080.0f) };
        g_fn_item_set_pos(item, &pos);
    }
    if (g_fn_item_set_scale) {
        float sx = scale_x < 0.05f ? 0.05f : (scale_x > 4.0f ? 4.0f : scale_x);
        float sy = scale_y < 0.05f ? 0.05f : (scale_y > 4.0f ? 4.0f : scale_y);
        struct vec2_abi sc = { sx, sy };
        g_fn_item_set_scale(item, &sc);
    }
    if (g_fn_item_set_crop) {
        int32_t c = crop_px < 0 ? 0 : (crop_px > 400 ? 400 : crop_px);
        struct obs_sceneitem_crop_abi cr = { c, c, c, c };
        g_fn_item_set_crop(item, &cr);
    }
    if (g_fn_item_set_vis) {
        g_fn_item_set_vis(item, visible != 0);
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

static int32_t set_source_filter_locked(
    void *target,
    const char *flt_name,
    const char *flt_id,
    const char *flt_json,
    int32_t enabled,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    if (!target || !g_fn_flt_get || !g_fn_flt_add || !g_fn_src_set_enabled) {
        write_err(err_buf, err_cap, out_err_len, "OBS filter symbols or target source unavailable.");
        return 0;
    }
    void *flt = g_fn_flt_get(target, flt_name);
    if (flt) {
        g_fn_src_set_enabled(flt, enabled != 0);
        g_fn_source_release(flt);
        return 1;
    }
    if (!enabled) return 1;

    void *cfg = (g_fn_data_from_json && flt_json) ? g_fn_data_from_json(flt_json) : NULL;
    flt = g_fn_source_create(flt_id, flt_name, cfg, NULL);
    if (cfg) g_fn_data_release(cfg);
    if (!flt) {
        char msg[160];
        snprintf(msg, sizeof(msg), "OBS filter '%s' unavailable.", flt_id);
        write_err(err_buf, err_cap, out_err_len, msg);
        return 0;
    }
    g_fn_flt_add(target, flt);
    g_fn_src_set_enabled(flt, true);
    g_fn_source_release(flt);
    return 1;
}

int32_t producer_obs_mic_set_filter(
    const uint8_t *kind_ptr,
    size_t kind_len,
    int32_t enabled,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    char kind[64];
    size_t kl = (kind_ptr && kind_len < sizeof(kind)) ? kind_len : 0;
    if (kl > 0) memcpy(kind, kind_ptr, kl);
    kind[kl] = '\0';

    const char *fname = NULL;
    const char *fid = NULL;
    const char *fjson = NULL;
    if (strcmp(kind, "noise_suppress") == 0) {
        fname = "Producer RNNoise"; fid = "noise_suppress_filter"; fjson = "{\"method\":\"rnnoise\"}";
    } else if (strcmp(kind, "noise_gate") == 0) {
        fname = "Producer Noise Gate"; fid = "noise_gate_filter"; fjson = "{\"close_threshold\":-32.0,\"open_threshold\":-26.0}";
    } else if (strcmp(kind, "compressor") == 0) {
        fname = "Producer Compressor"; fid = "compressor_filter"; fjson = "{\"ratio\":4.0,\"threshold\":-18.0,\"attack_time\":6,\"release_time\":60}";
    } else if (strcmp(kind, "limiter") == 0) {
        fname = "Producer Limiter"; fid = "limiter_filter"; fjson = "{\"threshold\":-3.0,\"release_time\":60}";
    } else {
        write_err(err_buf, err_cap, out_err_len, "Unknown audio filter kind.");
        return 0;
    }

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_mic_src) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Attach a live microphone before toggling audio filters.");
        return 0;
    }
    int32_t ok = set_source_filter_locked(g_mic_src, fname, fid, fjson, enabled, err_buf, err_cap, out_err_len);
    LeaveCriticalSection(&g_lock);
    return ok;
}

int32_t producer_obs_audio_set_advanced(
    int32_t track_idx,
    int32_t mono,
    int32_t sync_offset_ms,
    int32_t monitoring_type
) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    void *src = (track_idx == 0) ? g_mic_src : (track_idx == 1 ? g_desktop_src : NULL);
    if (!g_active || !src) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    if (g_fn_src_get_flags && g_fn_src_set_flags) {
        uint32_t flags = g_fn_src_get_flags(src);
        if (mono != 0) flags |= OBS_SOURCE_FLAG_FORCE_MONO;
        else flags &= ~OBS_SOURCE_FLAG_FORCE_MONO;
        g_fn_src_set_flags(src, flags);
    }
    if (g_fn_src_set_sync) {
        int32_t ms = sync_offset_ms < -500 ? -500 : (sync_offset_ms > 2000 ? 2000 : sync_offset_ms);
        g_fn_src_set_sync(src, (int64_t)ms * 1000000LL);
    }
    if (g_fn_src_set_mon) {
        int32_t mon = monitoring_type < 0 ? 0 : (monitoring_type > 2 ? 2 : monitoring_type);
        g_fn_src_set_mon(src, mon);
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_video_set_filter(
    const uint8_t *kind_ptr,
    size_t kind_len,
    int32_t enabled,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    char kind[64];
    size_t kl = (kind_ptr && kind_len < sizeof(kind)) ? kind_len : 0;
    if (kl > 0) memcpy(kind, kind_ptr, kl);
    kind[kl] = '\0';

    const char *fname = NULL;
    const char *fid = NULL;
    const char *fjson = NULL;
    if (strcmp(kind, "chroma_key") == 0) {
        fname = "Producer Chroma Key"; fid = "chroma_key_filter_v2"; fjson = "{\"key_color_type\":\"green\",\"similarity\":400,\"smoothness\":80}";
    } else if (strcmp(kind, "color_correction") == 0) {
        fname = "Producer Color"; fid = "color_filter"; fjson = "{\"contrast\":0.15,\"saturation\":0.12,\"gamma\":0.0}";
    } else if (strcmp(kind, "sharpen") == 0) {
        fname = "Producer Sharpen"; fid = "sharpness_filter"; fjson = "{\"sharpness\":0.18}";
    } else if (strcmp(kind, "crop_pad") == 0) {
        fname = "Producer Crop"; fid = "crop_filter"; fjson = "{\"left\":40,\"right\":40,\"top\":20,\"bottom\":20}";
    } else {
        write_err(err_buf, err_cap, out_err_len, "Unknown video filter kind.");
        return 0;
    }

    EnterCriticalSection(&g_lock);
    void *target = g_cam_src ? g_cam_src : (g_display_src ? g_display_src : (g_win_src ? g_win_src : g_color_src));
    if (!g_active || !target) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "No live video source available for filter.");
        return 0;
    }
    int32_t ok = set_source_filter_locked(target, fname, fid, fjson, enabled, err_buf, err_cap, out_err_len);
    LeaveCriticalSection(&g_lock);
    return ok;
}

int32_t producer_obs_record_pause(int32_t paused) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_recording || !g_output || !g_fn_out_pause) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    bool ok = g_fn_out_pause(g_output, paused != 0);
    LeaveCriticalSection(&g_lock);
    return ok ? 1 : 0;
}

int32_t producer_obs_record_is_paused(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    int32_t p = (g_recording && g_output && g_fn_out_paused && g_fn_out_paused(g_output)) ? 1 : 0;
    LeaveCriticalSection(&g_lock);
    return p;
}

int32_t producer_obs_video_configure(
    uint32_t width,
    uint32_t height,
    uint32_t fps_num,
    uint32_t fps_den,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;

    uint32_t w = width < 320 ? 320 : (width > 3840 ? 3840 : width);
    uint32_t h = height < 180 ? 180 : (height > 2160 ? 2160 : height);
    w &= ~1u;
    h &= ~1u;
    uint32_t fn = fps_num == 0 ? 30 : fps_num;
    uint32_t fd = fps_den == 0 ? 1 : fps_den;

    EnterCriticalSection(&g_lock);
    if (!g_active || !g_fn_reset_video) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before changing video format.");
        return 0;
    }
    bool any_stream = false;
    for (int i = 0; i < MAX_STREAM_SLOTS; i++) {
        if (g_stream_slots[i].active) any_stream = true;
    }
    if (g_recording || any_stream || g_replay_active || g_vcam_active) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Stop recording, streaming, replay, and virtual cam before changing resolution or FPS.");
        return 0;
    }

    if (g_raw_cb_added && g_fn_remove_raw_video_cb) {
        g_fn_remove_raw_video_cb(raw_video_cb, NULL);
        g_raw_cb_added = false;
    }

    char d3d11_path[2200];
    snprintf(d3d11_path, sizeof(d3d11_path), "%s/libobs-d3d11.dll", g_obs_dir_utf8);
    struct obs_video_info_abi ovi;
    memset(&ovi, 0, sizeof(ovi));
    ovi.graphics_module = d3d11_path;
    ovi.fps_num = fn;
    ovi.fps_den = fd;
    ovi.base_width = w;
    ovi.base_height = h;
    ovi.output_width = w;
    ovi.output_height = h;
    ovi.output_format = 2; // VIDEO_FORMAT_NV12
    ovi.adapter = 0;
    ovi.gpu_conversion = true;
    ovi.colorspace = 2;    // VIDEO_CS_709
    ovi.range = 1;         // VIDEO_RANGE_PARTIAL
    ovi.scale_type = 2;    // OBS_SCALE_BICUBIC

    int vrc = g_fn_reset_video(&ovi);

    struct video_scale_info_abi vsi;
    memset(&vsi, 0, sizeof(vsi));
    vsi.format = 6;     // VIDEO_FORMAT_RGBA
    vsi.width = LIVE_W;
    vsi.height = LIVE_H;
    vsi.range = 2;      // VIDEO_RANGE_FULL
    vsi.colorspace = 2; // VIDEO_CS_709
    if (g_fn_add_raw_video_cb) {
        g_fn_add_raw_video_cb(&vsi, raw_video_cb, NULL);
        g_raw_cb_added = true;
    }

    if (vrc != 0) {
        LeaveCriticalSection(&g_lock);
        char msg[128];
        snprintf(msg, sizeof(msg), "obs_reset_video failed (code %d).", vrc);
        write_err(err_buf, err_cap, out_err_len, msg);
        return 0;
    }

    g_video_w = w;
    g_video_h = h;
    g_video_fps = fn / fd;
    for (int i = 0; i < g_scene_count; i++) {
        if (g_scenes[i].color_src && g_fn_data_from_json && g_fn_source_update) {
            char jbuf[128];
            snprintf(jbuf, sizeof(jbuf), "{\"width\":%u,\"height\":%u}", g_video_w, g_video_h);
            void *cfg = g_fn_data_from_json(jbuf);
            if (cfg) {
                g_fn_source_update(g_scenes[i].color_src, cfg);
                g_fn_data_release(cfg);
            }
        }
    }
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_vcam_start(
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before enabling Virtual Camera.");
        return 0;
    }
    if (g_vcam_active) {
        LeaveCriticalSection(&g_lock);
        return 1;
    }
    if (!enum_type_exists(g_fn_enum_out_types, "virtualcam_output")) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "OBS virtualcam_output is not registered on this host (install/register OBS Virtual Camera).");
        return 0;
    }
    void *out = g_fn_output_create("virtualcam_output", "Producer Virtual Camera", NULL, NULL);
    if (!out) {
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, "Failed to create virtualcam_output.");
        return 0;
    }
    if (!g_fn_output_start(out)) {
        const char *le = g_fn_output_last_error ? g_fn_output_last_error(out) : NULL;
        char msg[256];
        snprintf(msg, sizeof(msg), "Virtual Camera failed to start: %s", (le && le[0]) ? le : "driver unavailable or not registered");
        g_fn_output_release(out);
        LeaveCriticalSection(&g_lock);
        write_err(err_buf, err_cap, out_err_len, msg);
        return 0;
    }
    g_vcam_out = out;
    g_vcam_active = true;
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_vcam_stop(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    stop_vcam_locked();
    LeaveCriticalSection(&g_lock);
    return 1;
}

int32_t producer_obs_vcam_is_active(void) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    int32_t a = g_vcam_active ? 1 : 0;
    LeaveCriticalSection(&g_lock);
    return a;
}

int32_t producer_obs_whip_start_slot(
    int32_t slot_idx,
    const uint8_t *url_ptr,
    size_t url_len,
    const uint8_t *token_ptr,
    size_t token_len,
    const uint8_t *enc_ptr,
    size_t enc_len,
    uint32_t bitrate_kbps,
    uint8_t *used_enc_buf,
    size_t used_enc_cap,
    uint32_t *out_used_enc_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    ensure_lock();
    if (out_err_len) *out_err_len = 0;
    if (out_used_enc_len) *out_used_enc_len = 0;
    if (slot_idx < 0 || slot_idx >= MAX_STREAM_SLOTS) {
        write_err(err_buf, err_cap, out_err_len, "Invalid stream slot index (0..3).");
        return 0;
    }
    if (!url_ptr || url_len < 8 || url_len >= 1024) {
        write_err(err_buf, err_cap, out_err_len, "Invalid WHIP server URL.");
        return 0;
    }

    char url_buf[1024];
    char tok_buf[512];
    memcpy(url_buf, url_ptr, url_len);
    url_buf[url_len] = '\0';
    size_t tl = (token_ptr && token_len < sizeof(tok_buf)) ? token_len : 0;
    if (tl > 0) memcpy(tok_buf, token_ptr, tl);
    tok_buf[tl] = '\0';

    if (strncmp(url_buf, "http://", 7) != 0 && strncmp(url_buf, "https://", 8) != 0) {
        SecureZeroMemory(tok_buf, sizeof(tok_buf));
        write_err(err_buf, err_cap, out_err_len, "WHIP URL must begin with https:// or http://.");
        return 0;
    }

    char req_enc[64];
    req_enc[0] = '\0';
    if (enc_ptr && enc_len > 0 && enc_len < sizeof(req_enc)) {
        memcpy(req_enc, enc_ptr, enc_len);
        req_enc[enc_len] = '\0';
    }

    struct rtmp_dest_slot *slot = &g_stream_slots[slot_idx];
    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(tok_buf, sizeof(tok_buf));
        write_err(err_buf, err_cap, out_err_len, "Start live OBS session before WHIP streaming.");
        return 0;
    }
    if (slot->active) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(tok_buf, sizeof(tok_buf));
        write_err(err_buf, err_cap, out_err_len, "That stream destination slot is already active.");
        return 0;
    }
    if (!enum_type_exists(g_fn_enum_out_types, "whip_output") || !g_fn_service_create || !g_fn_output_set_service) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(tok_buf, sizeof(tok_buf));
        write_err(err_buf, err_cap, out_err_len, "OBS whip_output plugin (obs-webrtc) is unavailable.");
        return 0;
    }

    char svc_json[2048];
    size_t spos = 0;
    svc_json[0] = '\0';
    buf_append_raw(svc_json, sizeof(svc_json), &spos, "{\"server\":");
    buf_append_json_str(svc_json, sizeof(svc_json), &spos, url_buf);
    buf_append_raw(svc_json, sizeof(svc_json), &spos, ",\"bearer_token\":");
    buf_append_json_str(svc_json, sizeof(svc_json), &spos, tok_buf);
    buf_append_raw(svc_json, sizeof(svc_json), &spos, "}");
    void *svc_cfg = g_fn_data_from_json ? g_fn_data_from_json(svc_json) : NULL;
    SecureZeroMemory(svc_json, sizeof(svc_json));
    if (!svc_cfg) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(tok_buf, sizeof(tok_buf));
        write_err(err_buf, err_cap, out_err_len, "Failed to construct WHIP service settings.");
        return 0;
    }
    char svc_name[64];
    snprintf(svc_name, sizeof(svc_name), "Producer WHIP Service %d", slot_idx);
    void *svc = g_fn_service_create("whip_custom", svc_name, svc_cfg, NULL);
    g_fn_data_release(svc_cfg);
    if (!svc) {
        LeaveCriticalSection(&g_lock);
        SecureZeroMemory(tok_buf, sizeof(tok_buf));
        write_err(err_buf, err_cap, out_err_len, "whip_custom service unavailable.");
        return 0;
    }

    uint32_t kbps = bitrate_kbps >= 500 ? bitrate_kbps : 4500;
    char venc_json[256];
    snprintf(venc_json, sizeof(venc_json), "{\"rate_control\":\"CBR\",\"bitrate\":%u,\"keyint_sec\":2}", kbps);
    const char *candidates[6];
    size_t n_cand = fill_encoder_candidates(req_enc, candidates);

    char out_name[64], venc_name[64], aenc_name[64];
    snprintf(out_name, sizeof(out_name), "Producer WHIP Stream %d", slot_idx);
    snprintf(venc_name, sizeof(venc_name), "Producer WHIP Video %d", slot_idx);
    snprintf(aenc_name, sizeof(aenc_name), "Producer WHIP Audio %d", slot_idx);

    char last_msg[512];
    snprintf(last_msg, sizeof(last_msg), "No H.264 encoder available for WHIP output.");
    void *output = NULL, *venc = NULL, *aenc = NULL, *signals = NULL;
    const char *chosen_enc = "";
    bool started = false;

    for (size_t i = 0; i < n_cand; i++) {
        if (!encoder_type_exists(candidates[i])) continue;
        output = g_fn_output_create("whip_output", out_name, NULL, NULL);
        if (!output) {
            snprintf(last_msg, sizeof(last_msg), "whip_output creation failed.");
            break;
        }
        g_fn_output_set_service(output, svc);
        void *venc_cfg = g_fn_data_from_json(venc_json);
        venc = g_fn_venc_create(candidates[i], venc_name, venc_cfg, NULL);
        if (venc_cfg) g_fn_data_release(venc_cfg);
        if (!venc) {
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL;
            continue;
        }
        const char *aenc_id = encoder_type_exists("ffmpeg_opus") ? "ffmpeg_opus" : "ffmpeg_aac";
        void *aenc_cfg = g_fn_data_from_json("{\"bitrate\":128}");
        aenc = g_fn_aenc_create(aenc_id, aenc_name, aenc_cfg, 0, NULL);
        if (aenc_cfg) g_fn_data_release(aenc_cfg);
        if (!aenc) {
            g_fn_enc_release(venc);
            g_fn_output_release(output);
            g_fn_wait_destroy();
            output = NULL; venc = NULL;
            continue;
        }
        g_fn_enc_set_video(venc, g_fn_get_video());
        g_fn_enc_set_audio(aenc, g_fn_get_audio());
        g_fn_output_set_venc(output, venc);
        g_fn_output_set_aenc(output, aenc, 0);

        InterlockedExchange(&slot->stop_received, 0);
        InterlockedExchange(&slot->stop_code, 0);
        signals = g_fn_output_signals ? g_fn_output_signals(output) : NULL;
        if (signals && g_fn_sig_connect) g_fn_sig_connect(signals, "stop", stream_stopped_cb, slot);

        if (g_fn_output_start(output)) {
            chosen_enc = candidates[i];
            started = true;
            break;
        }
        const char *le = g_fn_output_last_error ? g_fn_output_last_error(output) : NULL;
        snprintf(last_msg, sizeof(last_msg), "whip_output start(%s) failed: %s",
            candidates[i], (le && le[0]) ? le : "connection failed");
        redact_secret_inplace(last_msg, tok_buf);
        if (signals && g_fn_sig_disconnect) g_fn_sig_disconnect(signals, "stop", stream_stopped_cb, slot);
        g_fn_output_release(output);
        g_fn_wait_destroy();
        g_fn_enc_release(venc);
        g_fn_enc_release(aenc);
        g_fn_wait_destroy();
        output = NULL; venc = NULL; aenc = NULL; signals = NULL;
    }

    if (!started) {
        g_fn_service_release(svc);
        g_fn_wait_destroy();
        LeaveCriticalSection(&g_lock);
        redact_secret_inplace(last_msg, tok_buf);
        SecureZeroMemory(tok_buf, sizeof(tok_buf));
        write_err(err_buf, err_cap, out_err_len, last_msg);
        return 0;
    }

    slot->output = output;
    slot->svc = svc;
    slot->venc = venc;
    slot->aenc = aenc;
    slot->signals = signals;
    slot->active = true;
    if (used_enc_buf && used_enc_cap > 0 && out_used_enc_len) {
        size_t n = strlen(chosen_enc);
        if (n > used_enc_cap) n = used_enc_cap;
        memcpy(used_enc_buf, chosen_enc, n);
        *out_used_enc_len = (uint32_t)n;
    }
    LeaveCriticalSection(&g_lock);
    SecureZeroMemory(tok_buf, sizeof(tok_buf));
    return 1;
}

int32_t producer_obs_live_stats(
    uint8_t *out_json,
    size_t out_cap,
    uint32_t *out_len
) {
    ensure_lock();
    if (out_len) *out_len = 0;
    if (!out_json || out_cap < 128) return 0;

    EnterCriticalSection(&g_lock);
    if (!g_active) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    double active_fps = g_fn_active_fps ? g_fn_active_fps() : g_fps;
    double avg_ms = g_fn_avg_frame_ns ? ((double)g_fn_avg_frame_ns() / 1000000.0) : 0.0;
    uint32_t lagged = g_fn_lagged_frames ? g_fn_lagged_frames() : 0;
    uint32_t total_f = g_fn_total_frames ? g_fn_total_frames() : (uint32_t)g_frame_seq;
    double cpu_pct = (g_cpu_info && g_fn_cpu_query) ? g_fn_cpu_query(g_cpu_info) : 0.0;
    if (active_fps < 0.0 || active_fps > 1000.0) active_fps = 0.0;
    if (cpu_pct < 0.0 || cpu_pct > 100.0) cpu_pct = 0.0;
    bool rec_paused = (g_recording && g_output && g_fn_out_paused && g_fn_out_paused(g_output));
    bool rec_can_pause = (g_recording && g_output && g_fn_out_can_pause && g_fn_out_can_pause(g_output));

    int active_streams = 0;
    uint64_t total_bytes = 0;
    uint32_t total_dropped = 0;
    for (int i = 0; i < MAX_STREAM_SLOTS; i++) {
        if (g_stream_slots[i].active && g_stream_slots[i].output) {
            active_streams++;
            if (g_fn_output_total_bytes) total_bytes += g_fn_output_total_bytes(g_stream_slots[i].output);
            if (g_fn_output_frames_dropped) {
                int d = g_fn_output_frames_dropped(g_stream_slots[i].output);
                if (d > 0) total_dropped += (uint32_t)d;
            }
        }
    }

    const char *scene_name = (g_active_scene_idx >= 0 && g_active_scene_idx < g_scene_count)
        ? g_scenes[g_active_scene_idx].name : "";
    size_t n_src = count_enum_types(g_fn_enum_src_types);
    size_t n_flt = count_enum_types(g_fn_enum_flt_types);
    size_t n_trn = count_enum_types(g_fn_enum_trans_types);
    size_t n_out = count_enum_types(g_fn_enum_out_types);
    bool whip_reg = enum_type_exists(g_fn_enum_out_types, "whip_output");

    char *buf = (char *)out_json;
    size_t pos = 0;
    buf[0] = '\0';
    int hdr = snprintf(buf, out_cap,
        "{\"active_fps\":%.2f,\"avg_frame_ms\":%.2f,\"lagged_frames\":%u,\"total_frames\":%u,"
        "\"cpu_percent\":%.2f,\"video_w\":%u,\"video_h\":%u,\"video_fps\":%u,"
        "\"recording\":%s,\"recording_paused\":%s,\"record_can_pause\":%s,"
        "\"replay_active\":%s,\"vcam_active\":%s,"
        "\"active_streams\":%d,\"total_stream_bytes\":%llu,\"total_stream_dropped\":%u,"
        "\"active_scene\":",
        active_fps, avg_ms, lagged, total_f,
        cpu_pct, g_video_w, g_video_h, g_video_fps,
        g_recording ? "true" : "false",
        rec_paused ? "true" : "false",
        rec_can_pause ? "true" : "false",
        g_replay_active ? "true" : "false",
        g_vcam_active ? "true" : "false",
        active_streams,
        (unsigned long long)total_bytes,
        total_dropped
    );
    if (hdr > 0 && (size_t)hdr < out_cap) pos = (size_t)hdr;
    buf_append_json_str(buf, out_cap, &pos, scene_name);
    buf_append_raw(buf, out_cap, &pos, ",\"transition_kind\":");
    buf_append_json_str(buf, out_cap, &pos, g_transition_kind);
    char tail[256];
    snprintf(tail, sizeof(tail),
        ",\"transition_ms\":%u,\"registered_sources\":%zu,\"registered_filters\":%zu,"
        "\"registered_transitions\":%zu,\"registered_outputs\":%zu,\"whip_registered\":%s}",
        g_transition_ms, n_src, n_flt, n_trn, n_out, whip_reg ? "true" : "false"
    );
    buf_append_raw(buf, out_cap, &pos, tail);
    LeaveCriticalSection(&g_lock);
    if (out_len) *out_len = (uint32_t)pos;
    return 1;
}

// =========================================================================
// Windows DPAPI OS Credential Vault (user-account scoped via crypt32.dll)
// =========================================================================

struct dpapi_blob {
    DWORD cbData;
    BYTE *pbData;
};

typedef BOOL (WINAPI *crypt_protect_data_fn)(
    struct dpapi_blob *pDataIn,
    LPCWSTR szDataDescr,
    struct dpapi_blob *pOptionalEntropy,
    PVOID pvReserved,
    PVOID pPromptStruct,
    DWORD dwFlags,
    struct dpapi_blob *pDataOut
);

typedef BOOL (WINAPI *crypt_unprotect_data_fn)(
    struct dpapi_blob *pDataIn,
    LPWSTR *ppszDataDescr,
    struct dpapi_blob *pOptionalEntropy,
    PVOID pvReserved,
    PVOID pPromptStruct,
    DWORD dwFlags,
    struct dpapi_blob *pDataOut
);

static const BYTE kVaultEntropy[] = "ProducerBloodVaultV1";

static bool sanitize_vault_name(const uint8_t *name_ptr, size_t name_len, wchar_t *out_w, size_t out_cap) {
    if (!name_ptr || name_len == 0 || name_len > 64 || !out_w || out_cap < 2) return false;
    size_t j = 0;
    for (size_t i = 0; i < name_len && j + 1 < out_cap; i++) {
        unsigned char c = name_ptr[i];
        if (c >= 'A' && c <= 'Z') c = (unsigned char)(c + ('a' - 'A'));
        bool ok = (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-';
        if (!ok) return false;
        out_w[j++] = (wchar_t)c;
    }
    out_w[j] = L'\0';
    return j > 0;
}

static bool build_vault_paths(
    const uint8_t *dir_ptr,
    size_t dir_len,
    const uint8_t *name_ptr,
    size_t name_len,
    bool create_dirs,
    wchar_t *out_path_w,
    size_t out_cap
) {
    if (!dir_ptr || dir_len == 0 || dir_len > 1500) return false;
    wchar_t safe_name[80];
    if (!sanitize_vault_name(name_ptr, name_len, safe_name, 80)) return false;

    char dir_utf8[1501];
    memcpy(dir_utf8, dir_ptr, dir_len);
    dir_utf8[dir_len] = '\0';
    wchar_t base_w[1600];
    if (MultiByteToWideChar(CP_UTF8, 0, dir_utf8, -1, base_w, 1600) <= 0) return false;

    wchar_t vault_dir_w[1800];
    swprintf(vault_dir_w, 1800, L"%s\\vault", base_w);
    if (create_dirs) {
        CreateDirectoryW(base_w, NULL);
        CreateDirectoryW(vault_dir_w, NULL);
    }
    swprintf(out_path_w, out_cap, L"%s\\%s.dpapi", vault_dir_w, safe_name);
    return true;
}

int32_t producer_vault_save(
    const uint8_t *dir_ptr,
    size_t dir_len,
    const uint8_t *name_ptr,
    size_t name_len,
    const uint8_t *secret_ptr,
    size_t secret_len,
    uint8_t *err_buf,
    size_t err_cap,
    uint32_t *out_err_len
) {
    if (out_err_len) *out_err_len = 0;
    if (!secret_ptr || secret_len == 0 || secret_len > 2048) {
        write_err(err_buf, err_cap, out_err_len, "Invalid secret length for Windows DPAPI vault.");
        return 0;
    }

    wchar_t final_w[2049];
    if (!build_vault_paths(dir_ptr, dir_len, name_ptr, name_len, true, final_w, 2048)) {
        write_err(err_buf, err_cap, out_err_len, "Invalid vault directory or service name.");
        return 0;
    }

    HMODULE c32 = LoadLibraryW(L"crypt32.dll");
    if (!c32) {
        write_err(err_buf, err_cap, out_err_len, "Could not load crypt32.dll for Windows DPAPI.");
        return 0;
    }
    crypt_protect_data_fn fn_protect = (crypt_protect_data_fn)GetProcAddress(c32, "CryptProtectData");
    if (!fn_protect) {
        FreeLibrary(c32);
        write_err(err_buf, err_cap, out_err_len, "CryptProtectData symbol unavailable.");
        return 0;
    }

    uint8_t plain[2048];
    memcpy(plain, secret_ptr, secret_len);
    struct dpapi_blob in_blob = { (DWORD)secret_len, plain };
    struct dpapi_blob ent_blob = { (DWORD)(sizeof(kVaultEntropy) - 1), (BYTE *)kVaultEntropy };
    struct dpapi_blob out_blob = { 0, NULL };
    BOOL ok = fn_protect(&in_blob, L"ProducerStreamKey", &ent_blob, NULL, NULL, 0x1u, &out_blob);
    SecureZeroMemory(plain, sizeof(plain));
    FreeLibrary(c32);

    if (!ok || !out_blob.pbData || out_blob.cbData == 0) {
        if (out_blob.pbData) LocalFree(out_blob.pbData);
        write_err(err_buf, err_cap, out_err_len, "Windows DPAPI CryptProtectData failed.");
        return 0;
    }

    wchar_t tmp_w[2100];
    swprintf(tmp_w, 2100, L"%s.tmp", final_w);
    HANDLE hf = CreateFileW(tmp_w, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (hf == INVALID_HANDLE_VALUE) {
        LocalFree(out_blob.pbData);
        write_err(err_buf, err_cap, out_err_len, "Failed to create temporary DPAPI vault file.");
        return 0;
    }
    DWORD written = 0;
    BOOL wr_ok = WriteFile(hf, out_blob.pbData, out_blob.cbData, &written, NULL);
    FlushFileBuffers(hf);
    CloseHandle(hf);
    LocalFree(out_blob.pbData);

    if (!wr_ok || written != out_blob.cbData) {
        DeleteFileW(tmp_w);
        write_err(err_buf, err_cap, out_err_len, "Failed to write DPAPI vault blob.");
        return 0;
    }
    if (!MoveFileExW(tmp_w, final_w, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        DeleteFileW(tmp_w);
        write_err(err_buf, err_cap, out_err_len, "Failed to commit DPAPI vault blob.");
        return 0;
    }
    return 1;
}

int32_t producer_vault_load(
    const uint8_t *dir_ptr,
    size_t dir_len,
    const uint8_t *name_ptr,
    size_t name_len,
    uint8_t *out_buf,
    size_t out_cap,
    uint32_t *out_len
) {
    if (out_len) *out_len = 0;
    if (!out_buf || out_cap == 0) return 0;

    wchar_t final_w[2049];
    if (!build_vault_paths(dir_ptr, dir_len, name_ptr, name_len, false, final_w, 2048)) {
        return 0;
    }
    HANDLE hf = CreateFileW(final_w, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (hf == INVALID_HANDLE_VALUE) return 0;

    DWORD fsize = GetFileSize(hf, NULL);
    if (fsize == INVALID_FILE_SIZE || fsize == 0 || fsize > 16384) {
        CloseHandle(hf);
        return 0;
    }
    BYTE *enc_buf = (BYTE *)malloc(fsize);
    if (!enc_buf) {
        CloseHandle(hf);
        return 0;
    }
    DWORD got = 0;
    BOOL rd_ok = ReadFile(hf, enc_buf, fsize, &got, NULL);
    CloseHandle(hf);
    if (!rd_ok || got != fsize) {
        free(enc_buf);
        return 0;
    }

    HMODULE c32 = LoadLibraryW(L"crypt32.dll");
    if (!c32) {
        free(enc_buf);
        return 0;
    }
    crypt_unprotect_data_fn fn_unprotect = (crypt_unprotect_data_fn)GetProcAddress(c32, "CryptUnprotectData");
    if (!fn_unprotect) {
        FreeLibrary(c32);
        free(enc_buf);
        return 0;
    }

    struct dpapi_blob in_blob = { fsize, enc_buf };
    struct dpapi_blob ent_blob = { (DWORD)(sizeof(kVaultEntropy) - 1), (BYTE *)kVaultEntropy };
    struct dpapi_blob out_blob = { 0, NULL };
    BOOL ok = fn_unprotect(&in_blob, NULL, &ent_blob, NULL, NULL, 0x1u, &out_blob);
    free(enc_buf);
    FreeLibrary(c32);

    if (!ok || !out_blob.pbData || out_blob.cbData == 0 || out_blob.cbData > out_cap) {
        if (out_blob.pbData) {
            SecureZeroMemory(out_blob.pbData, out_blob.cbData);
            LocalFree(out_blob.pbData);
        }
        return 0;
    }
    memcpy(out_buf, out_blob.pbData, out_blob.cbData);
    *out_len = (uint32_t)out_blob.cbData;
    SecureZeroMemory(out_blob.pbData, out_blob.cbData);
    LocalFree(out_blob.pbData);
    return 1;
}

int32_t producer_vault_delete(
    const uint8_t *dir_ptr,
    size_t dir_len,
    const uint8_t *name_ptr,
    size_t name_len
) {
    wchar_t final_w[2049];
    if (!build_vault_paths(dir_ptr, dir_len, name_ptr, name_len, false, final_w, 2048)) {
        return 0;
    }
    if (GetFileAttributesW(final_w) == INVALID_FILE_ATTRIBUTES) return 0;
    return DeleteFileW(final_w) ? 1 : 0;
}

int32_t producer_vault_exists(
    const uint8_t *dir_ptr,
    size_t dir_len,
    const uint8_t *name_ptr,
    size_t name_len
) {
    wchar_t final_w[2049];
    if (!build_vault_paths(dir_ptr, dir_len, name_ptr, name_len, false, final_w, 2048)) {
        return 0;
    }
    return (GetFileAttributesW(final_w) != INVALID_FILE_ATTRIBUTES) ? 1 : 0;
}

int32_t producer_obs_live_mic_db(
    float *out_smooth_db,
    float *out_held_db,
    int32_t *out_clipped
) {
    ensure_lock();
    EnterCriticalSection(&g_lock);
    if (!g_active || !g_mic_volmeter) {
        LeaveCriticalSection(&g_lock);
        return 0;
    }
    ULONGLONG now = GetTickCount64();
    if (out_smooth_db) *out_smooth_db = g_mic_muted ? -60.0f : g_peak_db;
    if (out_held_db) *out_held_db = g_mic_muted ? -60.0f : g_held_db;
    if (out_clipped) *out_clipped = (!g_mic_muted && now < g_clip_until_ms) ? 1 : 0;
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
