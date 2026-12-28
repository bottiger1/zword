// The parts of functions MSVC compiles to funclets. Built by build.sh into
// fh4.dll and fh3.dll.
#include <excpt.h>

#define API extern "C" __declspec(dllexport)

struct Fault {
    int code;
};
struct Guard {
    int *held;
    __declspec(noinline) ~Guard() { *held = 0; }
};

int seen;

API __declspec(noinline) void risky(int k) {
    if (k == 3) throw Fault{k};
    if (k > 5) throw k;
    seen++;
}

API int caught_type(int k) {
    int result = 1;
    try {
        risky(k);
    } catch (const Fault &fault) {
        result = fault.code;
        seen = 10;
    }
    return result;
}

API void caught_and_rethrown(int k) {
    try {
        risky(k);
    } catch (...) {
        throw;
    }
}

// The inner block is the code of a catch of the outer one.
API void caught_twice(int k) {
    try {
        risky(k);
    } catch (Fault &) {
        try {
            risky(k + 1);
        } catch (...) {
            seen = 20;
        }
    }
}

API int cleaned_up(int k) {
    int held = k;
    Guard guard{&held};
    risky(k);
    return held;
}

API int finished(int k) {
    __try {
        risky(k);
    } __finally {
        seen = 30;
    }
    return seen;
}

API int filtered(int *p) {
    __try {
        return *p;
    } __except (seen == 3 ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH) {
        return -1;
    }
}
