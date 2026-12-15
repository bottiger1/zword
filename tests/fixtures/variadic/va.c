/* Variadic functions as GCC builds them: the prologue tests AL (the number
   of vector registers the caller used) before it saves XMM0..XMM7 for
   va_arg. `fixed` is no variadic function. Built by build.sh. */
#include <stdarg.h>
#define N __attribute__((noinline, visibility("default")))
N long vsum(int n, ...) {
    va_list ap;
    va_start(ap, n);
    long s = 0;
    for (int i = 0; i < n; i++) s += va_arg(ap, long);
    va_end(ap);
    return s;
}
N double vfsum(int n, ...) {
    va_list ap;
    va_start(ap, n);
    double s = 0;
    for (int i = 0; i < n; i++) s += va_arg(ap, double);
    va_end(ap);
    return s;
}
N long fixed(long a, long b) { return a * 3 + b; }
/* A named float parameter in XMM0: the save area starts at XMM1. */
N double vnamed(double first, int n, ...) {
    va_list ap;
    va_start(ap, n);
    double s = first;
    for (int i = 0; i < n; i++)
        s += va_arg(ap, double);
    va_end(ap);
    return s;
}
