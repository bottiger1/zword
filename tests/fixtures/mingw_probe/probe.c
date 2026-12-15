/* A variadic function with a frame of more than a page, built for
   x86_64-windows-gnu: the compiler calls the stack probe ___chkstk_ms
   (compiler-rt's form, in chkstk_ms.S) with the frame size in RAX, then
   lowers RSP by RAX. Built by build.sh. Never run. */
#include <stdarg.h>
#define N __attribute__((noinline, dllexport))
N int vformat(char *buf, int n, const char *fmt, va_list ap) {
    buf[0] = fmt[0];
    buf[1] = (char)va_arg(ap, int);
    return n;
}
N void emit(const char *s) { __asm__ volatile("" : : "r"(s) : "memory"); }
N void say(const char *fmt, ...) {
    char buf[8192];
    va_list ap;
    va_start(ap, fmt);
    vformat(buf, sizeof buf, fmt, ap);
    va_end(ap);
    emit(buf);
}
N void caller(int x) { say("%d %d", x, x + 1); }
N void entry(void) {}
