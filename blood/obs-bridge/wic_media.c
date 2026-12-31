// Custom Win32 native engine for Producer Blood:
// - WIC image decode (PNG/JPEG/BMP/TIFF/WebP) to straight-alpha RGBA8 with aspect-fit scaling
// - WIC PNG encoder from RGBA8
// - Win32 Job Object contained subprocess runner (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE + timeout)
// - Native UTF-8 Open/Save file dialogs (GetOpenFileNameW / GetSaveFileNameW)
// - Process detection (CreateToolhelp32Snapshot) to protect running obs64.exe sessions

#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <wincodec.h>
#include <commdlg.h>
#include <tlhelp32.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>

static int utf8_to_wide(const uint8_t *src, size_t len, wchar_t *dst, int cap) {
    if (!dst || cap <= 0) return 0;
    dst[0] = L'\0';
    if (!src || len == 0) return 0;
    char tmp[2049];
    size_t n = len > 2048 ? 2048 : len;
    memcpy(tmp, src, n);
    tmp[n] = '\0';
    return MultiByteToWideChar(CP_UTF8, 0, tmp, -1, dst, cap);
}

static size_t wide_to_utf8(const wchar_t *src, uint8_t *dst, size_t cap) {
    if (!src || !dst || cap == 0) return 0;
    int need = WideCharToMultiByte(CP_UTF8, 0, src, -1, (char *)dst, (int)cap, NULL, NULL);
    if (need <= 1) return 0;
    return (size_t)(need - 1);
}

// Returns 1 if an executable matching exe_name_utf8 (case-insensitive) is running.
int32_t producer_process_running(const uint8_t *name_ptr, size_t name_len) {
    wchar_t target[260];
    if (utf8_to_wide(name_ptr, name_len, target, 260) <= 0) return 0;

    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) return 0;

    PROCESSENTRY32W pe;
    memset(&pe, 0, sizeof(pe));
    pe.dwSize = sizeof(pe);
    int32_t found = 0;
    if (Process32FirstW(snap, &pe)) {
        do {
            if (_wcsicmp(pe.szExeFile, target) == 0) {
                found = 1;
                break;
            }
        } while (Process32NextW(snap, &pe));
    }
    CloseHandle(snap);
    return found;
}

// Decode image via Windows Imaging Component to straight-alpha RGBA8, aspect-fit within max_w x max_h.
// Returns 1 on success, 0 on failure.
int32_t producer_wic_decode_rgba(
    const uint8_t *path_ptr,
    size_t path_len,
    int32_t max_w,
    int32_t max_h,
    uint8_t *out_rgba,
    size_t out_cap,
    int32_t *out_w,
    int32_t *out_h
) {
    if (out_w) *out_w = 0;
    if (out_h) *out_h = 0;
    if (!path_ptr || path_len == 0 || !out_rgba || out_cap == 0 || max_w <= 0 || max_h <= 0) {
        return 0;
    }

    wchar_t wpath[2049];
    if (utf8_to_wide(path_ptr, path_len, wpath, 2048) <= 0) return 0;

    HRESULT co = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    bool uninit = SUCCEEDED(co);

    IWICImagingFactory *factory = NULL;
    IWICBitmapDecoder *decoder = NULL;
    IWICBitmapFrameDecode *frame = NULL;
    IWICBitmapScaler *scaler = NULL;
    IWICFormatConverter *conv = NULL;
    int32_t ok = 0;

    HRESULT hr = CoCreateInstance(
        &CLSID_WICImagingFactory,
        NULL,
        CLSCTX_INPROC_SERVER,
        &IID_IWICImagingFactory,
        (void **)&factory
    );
    if (FAILED(hr) || !factory) goto done;

    hr = IWICImagingFactory_CreateDecoderFromFilename(
        factory, wpath, NULL, GENERIC_READ, WICDecodeMetadataCacheOnLoad, &decoder
    );
    if (FAILED(hr) || !decoder) goto done;

    hr = IWICBitmapDecoder_GetFrame(decoder, 0, &frame);
    if (FAILED(hr) || !frame) goto done;

    UINT src_w = 0, src_h = 0;
    hr = IWICBitmapFrameDecode_GetSize(frame, &src_w, &src_h);
    if (FAILED(hr) || src_w == 0 || src_h == 0) goto done;

    UINT dst_w = src_w, dst_h = src_h;
    if ((int32_t)src_w > max_w || (int32_t)src_h > max_h) {
        double sx = (double)max_w / (double)src_w;
        double sy = (double)max_h / (double)src_h;
        double s = sx < sy ? sx : sy;
        dst_w = (UINT)(src_w * s);
        dst_h = (UINT)(src_h * s);
        if (dst_w == 0) dst_w = 1;
        if (dst_h == 0) dst_h = 1;
    }

    size_t stride = (size_t)dst_w * 4u;
    size_t total = stride * (size_t)dst_h;
    if (total > out_cap) goto done;

    IWICBitmapSource *src_for_conv = (IWICBitmapSource *)frame;
    if (dst_w != src_w || dst_h != src_h) {
        hr = IWICImagingFactory_CreateBitmapScaler(factory, &scaler);
        if (FAILED(hr) || !scaler) goto done;
        hr = IWICBitmapScaler_Initialize(scaler, (IWICBitmapSource *)frame, dst_w, dst_h, WICBitmapInterpolationModeFant);
        if (FAILED(hr)) goto done;
        src_for_conv = (IWICBitmapSource *)scaler;
    }

    hr = IWICImagingFactory_CreateFormatConverter(factory, &conv);
    if (FAILED(hr) || !conv) goto done;

    hr = IWICFormatConverter_Initialize(
        conv,
        src_for_conv,
        &GUID_WICPixelFormat32bppRGBA,
        WICBitmapDitherTypeNone,
        NULL,
        0.0,
        WICBitmapPaletteTypeCustom
    );
    if (FAILED(hr)) goto done;

    hr = IWICFormatConverter_CopyPixels(conv, NULL, (UINT)stride, (UINT)total, out_rgba);
    if (FAILED(hr)) goto done;

    if (out_w) *out_w = (int32_t)dst_w;
    if (out_h) *out_h = (int32_t)dst_h;
    ok = 1;

done:
    if (conv) IWICFormatConverter_Release(conv);
    if (scaler) IWICBitmapScaler_Release(scaler);
    if (frame) IWICBitmapFrameDecode_Release(frame);
    if (decoder) IWICBitmapDecoder_Release(decoder);
    if (factory) IWICImagingFactory_Release(factory);
    if (uninit) CoUninitialize();
    return ok;
}

// Encode straight-alpha RGBA8 pixels to a PNG file via WIC.
// Returns 1 on success, 0 on failure.
int32_t producer_wic_encode_png(
    const uint8_t *path_ptr,
    size_t path_len,
    const uint8_t *rgba,
    size_t rgba_len,
    int32_t w,
    int32_t h
) {
    if (!path_ptr || path_len == 0 || !rgba || w <= 0 || h <= 0) return 0;
    size_t stride = (size_t)w * 4u;
    size_t expected = stride * (size_t)h;
    if (rgba_len < expected) return 0;

    wchar_t wpath[2049];
    if (utf8_to_wide(path_ptr, path_len, wpath, 2048) <= 0) return 0;

    HRESULT co = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    bool uninit = SUCCEEDED(co);

    IWICImagingFactory *factory = NULL;
    IWICStream *stream = NULL;
    IWICBitmapEncoder *encoder = NULL;
    IWICBitmapFrameEncode *frame = NULL;
    int32_t ok = 0;

    HRESULT hr = CoCreateInstance(
        &CLSID_WICImagingFactory,
        NULL,
        CLSCTX_INPROC_SERVER,
        &IID_IWICImagingFactory,
        (void **)&factory
    );
    if (FAILED(hr) || !factory) goto done;

    hr = IWICImagingFactory_CreateStream(factory, &stream);
    if (FAILED(hr) || !stream) goto done;

    hr = IWICStream_InitializeFromFilename(stream, wpath, GENERIC_WRITE);
    if (FAILED(hr)) goto done;

    hr = IWICImagingFactory_CreateEncoder(factory, &GUID_ContainerFormatPng, NULL, &encoder);
    if (FAILED(hr) || !encoder) goto done;

    hr = IWICBitmapEncoder_Initialize(encoder, (IStream *)stream, WICBitmapEncoderNoCache);
    if (FAILED(hr)) goto done;

    hr = IWICBitmapEncoder_CreateNewFrame(encoder, &frame, NULL);
    if (FAILED(hr) || !frame) goto done;

    hr = IWICBitmapFrameEncode_Initialize(frame, NULL);
    if (FAILED(hr)) goto done;

    hr = IWICBitmapFrameEncode_SetSize(frame, (UINT)w, (UINT)h);
    if (FAILED(hr)) goto done;

    WICPixelFormatGUID fmt = GUID_WICPixelFormat32bppBGRA;
    hr = IWICBitmapFrameEncode_SetPixelFormat(frame, &fmt);
    if (FAILED(hr)) goto done;

    // WIC PNG encoder expects BGRA on Windows; convert row-by-row on the fly.
    uint8_t *bgra = (uint8_t *)HeapAlloc(GetProcessHeap(), 0, expected);
    if (!bgra) goto done;
    for (size_t i = 0; i < expected; i += 4u) {
        bgra[i + 0] = rgba[i + 2];
        bgra[i + 1] = rgba[i + 1];
        bgra[i + 2] = rgba[i + 0];
        bgra[i + 3] = rgba[i + 3];
    }

    hr = IWICBitmapFrameEncode_WritePixels(frame, (UINT)h, (UINT)stride, (UINT)expected, bgra);
    HeapFree(GetProcessHeap(), 0, bgra);
    if (FAILED(hr)) goto done;

    hr = IWICBitmapFrameEncode_Commit(frame);
    if (FAILED(hr)) goto done;

    hr = IWICBitmapEncoder_Commit(encoder);
    if (FAILED(hr)) goto done;

    ok = 1;

done:
    if (frame) IWICBitmapFrameEncode_Release(frame);
    if (encoder) IWICBitmapEncoder_Release(encoder);
    if (stream) IWICStream_Release(stream);
    if (factory) IWICImagingFactory_Release(factory);
    if (uninit) CoUninitialize();
    return ok;
}

// Run a child command inside a Win32 Job Object (KILL_ON_JOB_CLOSE) with timeout and captured output.
// Returns: 1 = ran and exited, 2 = timed out (job terminated), 0 = spawn failure.
int32_t producer_job_run(
    const uint8_t *cmd_ptr,
    size_t cmd_len,
    const uint8_t *cwd_ptr,
    size_t cwd_len,
    int32_t timeout_ms,
    uint8_t *out_buf,
    size_t out_cap,
    uint32_t *out_len,
    int32_t *out_exit_code
) {
    if (out_len) *out_len = 0;
    if (out_exit_code) *out_exit_code = -1;
    if (!cmd_ptr || cmd_len == 0 || cmd_len > 16000) return 0;

    char cmd_utf8[16001];
    memcpy(cmd_utf8, cmd_ptr, cmd_len);
    cmd_utf8[cmd_len] = '\0';
    wchar_t wcmd[16001];
    if (MultiByteToWideChar(CP_UTF8, 0, cmd_utf8, -1, wcmd, 16000) <= 0) return 0;

    wchar_t wcwd[2049];
    LPCWSTR cwd_arg = NULL;
    if (cwd_ptr && cwd_len > 0) {
        if (utf8_to_wide(cwd_ptr, cwd_len, wcwd, 2048) > 0) {
            cwd_arg = wcwd;
        }
    }

    SECURITY_ATTRIBUTES sa;
    memset(&sa, 0, sizeof(sa));
    sa.nLength = sizeof(sa);
    sa.bInheritHandle = TRUE;

    HANDLE read_pipe = NULL;
    HANDLE write_pipe = NULL;
    if (!CreatePipe(&read_pipe, &write_pipe, &sa, 0)) return 0;
    SetHandleInformation(read_pipe, HANDLE_FLAG_INHERIT, 0);

    HANDLE job = CreateJobObjectW(NULL, NULL);
    if (!job) {
        CloseHandle(read_pipe);
        CloseHandle(write_pipe);
        return 0;
    }
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION jli;
    memset(&jli, 0, sizeof(jli));
    jli.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    SetInformationJobObject(job, JobObjectExtendedLimitInformation, &jli, sizeof(jli));

    STARTUPINFOW si;
    memset(&si, 0, sizeof(si));
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    si.hStdOutput = write_pipe;
    si.hStdError = write_pipe;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);

    PROCESS_INFORMATION pi;
    memset(&pi, 0, sizeof(pi));

    BOOL created = CreateProcessW(
        NULL,
        wcmd,
        NULL,
        NULL,
        TRUE,
        CREATE_NO_WINDOW | CREATE_SUSPENDED,
        NULL,
        cwd_arg,
        &si,
        &pi
    );
    CloseHandle(write_pipe);
    if (!created) {
        CloseHandle(read_pipe);
        CloseHandle(job);
        return 0;
    }

    AssignProcessToJobObject(job, pi.hProcess);
    ResumeThread(pi.hThread);
    CloseHandle(pi.hThread);

    DWORD limit_ms = timeout_ms > 0 ? (DWORD)timeout_ms : 30000u;
    ULONGLONG start_tick = GetTickCount64();
    size_t used = 0;
    bool timed_out = false;

    for (;;) {
        DWORD avail = 0;
        if (PeekNamedPipe(read_pipe, NULL, 0, NULL, &avail, NULL) && avail > 0) {
            uint8_t scratch[4096];
            DWORD to_read = avail > sizeof(scratch) ? (DWORD)sizeof(scratch) : avail;
            DWORD got = 0;
            if (ReadFile(read_pipe, scratch, to_read, &got, NULL) && got > 0) {
                if (out_buf && used < out_cap) {
                    size_t copy_n = got;
                    if (used + copy_n > out_cap) copy_n = out_cap - used;
                    memcpy(out_buf + used, scratch, copy_n);
                    used += copy_n;
                }
                continue;
            }
        }
        DWORD wait = WaitForSingleObject(pi.hProcess, 25);
        if (wait == WAIT_OBJECT_0) {
            // Drain any remaining bytes buffered in the pipe.
            for (;;) {
                DWORD left = 0;
                if (!PeekNamedPipe(read_pipe, NULL, 0, NULL, &left, NULL) || left == 0) break;
                uint8_t scratch[4096];
                DWORD to_read = left > sizeof(scratch) ? (DWORD)sizeof(scratch) : left;
                DWORD got = 0;
                if (!ReadFile(read_pipe, scratch, to_read, &got, NULL) || got == 0) break;
                if (out_buf && used < out_cap) {
                    size_t copy_n = got;
                    if (used + copy_n > out_cap) copy_n = out_cap - used;
                    memcpy(out_buf + used, scratch, copy_n);
                    used += copy_n;
                }
            }
            break;
        }
        if ((GetTickCount64() - start_tick) >= (ULONGLONG)limit_ms) {
            timed_out = true;
            TerminateJobObject(job, 1);
            WaitForSingleObject(pi.hProcess, 2000);
            break;
        }
    }

    DWORD exit_code = 1;
    GetExitCodeProcess(pi.hProcess, &exit_code);
    if (out_len) *out_len = (uint32_t)used;
    if (out_exit_code) *out_exit_code = (int32_t)exit_code;

    CloseHandle(read_pipe);
    CloseHandle(pi.hProcess);
    CloseHandle(job);
    return timed_out ? 2 : 1;
}

// Native Win32 open file dialog. filter_utf8 uses '|' separators, e.g. "Media|*.mp4;*.png|All|*.*".
int32_t producer_dialog_open_file(
    const uint8_t *title_ptr,
    size_t title_len,
    const uint8_t *filter_ptr,
    size_t filter_len,
    uint8_t *out_path,
    size_t out_cap,
    uint32_t *out_len
) {
    if (out_len) *out_len = 0;
    if (!out_path || out_cap == 0) return 0;

    wchar_t wtitle[256];
    utf8_to_wide(title_ptr, title_len, wtitle, 256);

    wchar_t wfilter[512];
    memset(wfilter, 0, sizeof(wfilter));
    if (filter_ptr && filter_len > 0) {
        int flen = utf8_to_wide(filter_ptr, filter_len, wfilter, 508);
        for (int i = 0; i < flen; i++) {
            if (wfilter[i] == L'|') wfilter[i] = L'\0';
        }
    } else {
        wcscpy(wfilter, L"All Files");
        wcscpy(wfilter + 10, L"*.*");
    }

    wchar_t file_buf[2048];
    file_buf[0] = L'\0';

    OPENFILENAMEW ofn;
    memset(&ofn, 0, sizeof(ofn));
    ofn.lStructSize = sizeof(ofn);
    ofn.lpstrFilter = wfilter;
    ofn.lpstrFile = file_buf;
    ofn.nMaxFile = 2048;
    ofn.lpstrTitle = wtitle[0] ? wtitle : L"Open file";
    ofn.Flags = OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;

    if (!GetOpenFileNameW(&ofn)) return 0;
    size_t n = wide_to_utf8(file_buf, out_path, out_cap);
    if (out_len) *out_len = (uint32_t)n;
    return n > 0 ? 1 : 0;
}

int32_t producer_dialog_save_file(
    const uint8_t *title_ptr,
    size_t title_len,
    const uint8_t *default_name_ptr,
    size_t default_name_len,
    uint8_t *out_path,
    size_t out_cap,
    uint32_t *out_len
) {
    if (out_len) *out_len = 0;
    if (!out_path || out_cap == 0) return 0;

    wchar_t wtitle[256];
    utf8_to_wide(title_ptr, title_len, wtitle, 256);
    wchar_t file_buf[2048];
    utf8_to_wide(default_name_ptr, default_name_len, file_buf, 2048);

    OPENFILENAMEW ofn;
    memset(&ofn, 0, sizeof(ofn));
    ofn.lStructSize = sizeof(ofn);
    ofn.lpstrFilter = L"All Files\0*.*\0";
    ofn.lpstrFile = file_buf;
    ofn.nMaxFile = 2048;
    ofn.lpstrTitle = wtitle[0] ? wtitle : L"Save file";
    ofn.Flags = OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;

    if (!GetSaveFileNameW(&ofn)) return 0;
    size_t n = wide_to_utf8(file_buf, out_path, out_cap);
    if (out_len) *out_len = (uint32_t)n;
    return n > 0 ? 1 : 0;
}
