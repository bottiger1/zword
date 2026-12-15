/* Microsoft x64 variadic functions (built for x86_64-windows-gnu): each
   prologue spills the registers past its fixed parameters to the home
   space, and va_start points at the first of them. fixed_addr hands the
   address of a fixed parameter's home slot to a callee instead. */
#include <stdarg.h>

__declspec(dllexport) __attribute__((noinline)) long long v_sum(int n, ...) {
    va_list ap;
    va_start(ap, n);
    long long s = 0;
    for (int i = 0; i < n; i++) s += va_arg(ap, long long);
    va_end(ap);
    return s;
}

__declspec(dllexport) __attribute__((noinline)) long long v_buf(long long *out, int n, ...) {
    va_list ap;
    va_start(ap, n);
    long long s = 0;
    for (int i = 0; i < n; i++) s += va_arg(ap, long long);
    va_end(ap);
    *out = s;
    return s;
}

__declspec(dllexport) __attribute__((noinline)) long long peek(volatile long long *p) { return *p; }

__declspec(dllexport) __attribute__((noinline)) long long fixed_addr(long long a, long long b, long long c, long long d) {
    return peek(&d) + a + b + c;
}

__declspec(dllexport) long long c_one(long long a) { return v_sum(1, a) + 1; }
__declspec(dllexport) long long c_two(long long a, long long b) { return v_sum(2, a, b) + 1; }
__declspec(dllexport) long long c_buf(long long *o, long long a) { return v_buf(o, 1, a) + 1; }
__declspec(dllexport) long long c_fixed(long long a) { return fixed_addr(a, 2, 3, 4) + 1; }
__declspec(dllexport) long long c_five(long long a) { return v_sum(5, a, 2, 3, 4, 5) + 1; }
