// What callers.cpp calls: functions that never return, and functions that only look so.
// Built by build.sh; see README.md.
#include "ends.h"

#ifdef _WIN32
extern "C" __declspec(dllimport) void __stdcall RaiseException(unsigned long code, unsigned long flags, unsigned long count,
                                                              const unsigned long long *arguments);
extern "C" __declspec(dllimport) void *__stdcall GetCurrentProcess();
extern "C" __declspec(dllimport) int __stdcall TerminateProcess(void *process, unsigned code);
extern "C" __declspec(dllimport) void __stdcall ExitProcess(unsigned code);
#ifdef _MSC_VER
extern "C" __declspec(noreturn) void __cdecl _invalid_parameter_noinfo_noreturn(void);
#else
extern "C" __attribute__((noreturn)) void abort(void);
#endif
#define END(code) ExitProcess(code)
#else
extern "C" __attribute__((noreturn)) void exit(int code);
#define END(code) exit(code)
#endif

volatile int last;
Guard::~Guard() { last = last + 1; }

// Never return.
void fail(int code) { throw Failure{code}; }
void fail_twice(int code) {
    last = code;
    fail(code + 1);
}
void quit(int code) {
    last = code;
    END(code);
}
// Its own cleanup runs, then the exception goes on.
void fail_guarded(int code) {
    Guard guard;
    fail(code + 2);
}

// Return.
void fail_if(int code) {
    if (code < -5)
        throw Failure{code};
    last = code;
}
int caught(int code) {
    try {
        throw Failure{code};
    } catch (const Failure &failure) {
        last = failure.code;
    }
    return last + 5;
}
int caught_forward(int code) {
    last = code;
    return caught(code + 1);
}
int caught_call(int code) {
    try {
        fail(code);
    } catch (const Failure &failure) {
        last = failure.code;
    }
    return last + 6;
}
int caught_call_forward(int code) {
    last = code;
    return caught_call(code + 1);
}
#ifdef _WIN32
// Never returns: the C runtime ends the process.
void fail_runtime(int code) {
    last = code;
#ifdef _MSC_VER
    _invalid_parameter_noinfo_noreturn();
#else
    abort();
#endif
}
// A handler may continue an exception raised without EXCEPTION_NONCONTINUABLE.
void raise_continuable(int code) {
    unsigned long long argument = code;
    RaiseException(0xE06D7363, 0, 1, &argument);
}
// Not a C++ exception: what the code after the call is for is not known.
void raise_other(int code) {
    unsigned long long argument = code;
    RaiseException(0xE0001234, 1, 1, &argument);
}
// Ends another process, or this one: the code does not say.
void kill(void *process) { TerminateProcess(process, 0xC0000417); }
#endif
