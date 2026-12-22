// One caller for each function of callees.cpp: what follows the call runs only where the function returns.
// Built by build.sh; see README.md.
#include "ends.h"

API int report(int value) {
    last = value;
    return value * 3;
}

#define CALLER(name, call)                                                                                             \
    API int use_##name(int value) {                                                                                    \
        Guard guard;                                                                                                   \
        if (value < 0)                                                                                                 \
            call;                                                                                                      \
        return report(value + 1);                                                                                      \
    }
CALLER(fail, fail(value))
CALLER(fail_twice, fail_twice(value))
CALLER(fail_guarded, fail_guarded(value))
CALLER(quit, quit(value))
CALLER(fail_if, fail_if(value))
CALLER(caught, value = caught(value))
CALLER(caught_forward, value = caught_forward(value))
CALLER(caught_call, value = caught_call(value))
CALLER(caught_call_forward, value = caught_call_forward(value))
#ifdef _WIN32
CALLER(fail_runtime, fail_runtime(value))
CALLER(raise_continuable, raise_continuable(value))
CALLER(raise_other, raise_other(value))
CALLER(kill, kill(&guard))
#endif
