#include <stdint.h>
#include <windows.h>

typedef DWORD (WINAPI *GetCurrentProcessIdFn)(void);

uint32_t producer_win_pid(void) {
    return (uint32_t)GetCurrentProcessId();
}

int32_t producer_win_load_kernel32(void) {
    HMODULE mod = LoadLibraryW(L"kernel32.dll");
    if (!mod) {
        return 0;
    }
    GetCurrentProcessIdFn fn = (GetCurrentProcessIdFn)GetProcAddress(mod, "GetCurrentProcessId");
    int32_t ok = (fn != NULL && fn() == GetCurrentProcessId()) ? 1 : 0;
    FreeLibrary(mod);
    return ok;
}

uint64_t producer_win_tick_ms(void) {
    return (uint64_t)GetTickCount64();
}
