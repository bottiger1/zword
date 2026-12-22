// Leaves without unwind data whose own __debugbreak stands between a
// return and code only a jump of the same leaf reaches: that INT3 is an
// instruction, not padding. EDIT changes only the tail of `joined`.
#include <intrin.h>
#define EXPORT extern "C" __declspec(dllexport)

volatile int g, h;

EXPORT int joined(int a, int b)
{
    if (a) {
        g = a;
        h = 2;
        goto tail;
    }
    if (b) {
        h = b;
        return 7;
    }
    __debugbreak();
tail:
    g = h + 5;
#if EDIT
    h = g * 13;
#else
    h = g * 7;
#endif
    return g + 1;
}

EXPORT void chained(int a, int b)
{
    if (a == 1) {
        g = 1;
        h = 9;
    } else if (a == 2) {
        g = 2;
        return;
    } else {
        __debugbreak();
    }
    g = h * 11 + b;
    h = g + 3;
    g = h;
}
