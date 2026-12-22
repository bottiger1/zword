/* A library that reports through functions of the program that loads it. The
   C library has functions of these names too, and with nothing else to link
   against, each of them gets a version of it here. */
#include "ends.h"

void err(int), errx(int), verr(int), verrx(int), error(int), error_at_line(int);
API int plug_last;

#define USE(name) \
    API int use_##name(int value) { \
        if (value < 0) \
            name(-4); \
        plug_last = value + 11; \
        return value * 3; \
    }
USE(err)
USE(errx)
USE(verr)
USE(verrx)
USE(error)
USE(error_at_line)

NOINLINE static void warn_err(int value) {
    plug_last = value;
    err(value);
    plug_last = value + 2;
}
USE(warn_err)

/* The C standard reserves the first three names and POSIX the others: a
   program may not define them. */
void abort(void), exit(int), _Exit(int), _exit(int), pthread_exit(void *), siglongjmp(long long *, int);
API int stop_abort(int value) {
    if (value < 0)
        abort();
    return value * 3;
}
API int stop_exit(int value) {
    if (value < 0)
        exit(4);
    return value * 3;
}
API int stop__Exit(int value) {
    if (value < 0)
        _Exit(4);
    return value * 3;
}
API int stop__exit(int value) {
    if (value < 0)
        _exit(4);
    return value * 3;
}
API int stop_pthread_exit(int value) {
    if (value < 0)
        pthread_exit(&plug_last);
    return value * 3;
}
API int stop_siglongjmp(int value, long long *place) {
    if (value < 0)
        siglongjmp(place, 4);
    return value * 3;
}
