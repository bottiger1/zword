// Calls of functions named like ones that never return. Built by build.sh; see README.md.
#include "ends.h"
#ifdef _MSC_VER
__declspec(noreturn) void abort(void);
#else
__attribute__((noreturn)) void abort(void);
#endif
IMPORT void terminate(int code);
IMPORT void err(int code);
IMPORT void errx(int code);
IMPORT void error(int status, int number, const char *format, ...);

API volatile int last;

// Return: own.c defines what they call.
NOINLINE void stop_job(int code) {
    last = code;
    terminate(code);
}
NOINLINE void log_err(int code) {
    last = code + 1;
    err(code);
}
NOINLINE void log_error(int code) {
    last = code + 2;
    error(1, code, "failed");
    last = code + 3;
}
#ifdef _WIN32
IMPORT void ExitThread(int code);
NOINLINE void leave(int code) {
    last = code + 4;
    ExitThread(code);
}
#else
// This program's own, whatever another system calls so.
NOINLINE void ExitThread(int code) {
    if (code != 5)
        last = code + 5;
}
NOINLINE static void quick_exit(int code) {
    if (code != 6)
        last = code + 6;
}
NOINLINE void leave(int code) {
    last = code + 4;
    ExitThread(code);
    last = code + 7;
}
NOINLINE void leave_quickly(int code) {
    last = code + 8;
    quick_exit(code);
    last = code + 9;
}
#endif
// Never returns: the C library's.
NOINLINE void stop(int code) {
    last = code + 10;
    abort();
}

#define CALLER(name)                                                                                                   \
    API int use_##name(int value) {                                                                                    \
        if (value < 0)                                                                                                 \
            name(value);                                                                                               \
        last = value + 11;                                                                                             \
        return value * 3;                                                                                              \
    }
CALLER(stop_job)
CALLER(log_err)
CALLER(log_error)
CALLER(leave)
CALLER(terminate)
CALLER(errx)
CALLER(stop)
#ifndef _WIN32
CALLER(leave_quickly)
#endif
