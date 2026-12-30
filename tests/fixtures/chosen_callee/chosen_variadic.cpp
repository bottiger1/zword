// Calls through a pointer to one of two variadic functions.
#include <stdarg.h>

__attribute__((noinline)) static int add_all(int n, ...) {
    va_list list;
    va_start(list, n);
    int sum = 0;
    while (n--)
        sum += va_arg(list, int);
    va_end(list);
    return sum;
}

__attribute__((noinline)) static int take_all(int n, ...) {
    va_list list;
    va_start(list, n);
    int rest = 9;
    while (n--)
        rest -= va_arg(list, int);
    va_end(list);
    return rest;
}

extern "C" __attribute__((visibility("default"))) int chosen_variadic(int k, int a, int b) {
    auto f = k > 3 ? add_all : take_all;
    return f(2, a + 5, b + 6) + 1;
}
