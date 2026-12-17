// FH3 tables with the runtime linked in (/MT): the language handler is the
// static __CxxFrameHandler3, and a function with a stack buffer gets the
// cookie-checking wrapper in front of it. Synthetic names only.
#include <cstring>
struct Fault {
    int code;
};
__declspec(noinline) void raise_fault(int code) {
    if (code > 3)
        throw Fault{code};
}
extern "C" __declspec(dllexport) int catch_fault(int code) {
    try {
        raise_fault(code);
    } catch (const Fault &fault) {
        return fault.code;
    }
    return 0;
}
extern "C" __declspec(dllexport) int catch_with_buffer(const char *text, int code) {
    char buffer[64];
    strncpy(buffer, text, sizeof buffer - 1);
    buffer[sizeof buffer - 1] = 0;
    try {
        raise_fault(code + buffer[0]);
    } catch (...) {
        return -1;
    }
    return (int)strlen(buffer);
}
