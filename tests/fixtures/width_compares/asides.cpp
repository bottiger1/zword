// What an answered comparison must not bring into the text: the stack cookie
// of the compiler, a test of a constant alone, and a complaint about a call
// that nothing makes. Every `x > most` below is false for each `x`.
#ifdef _MSC_VER
#include <intrin.h>
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#define HIDE(limit)
#define NOTHING __nop()
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline, noclone))
#define HIDE(limit) __asm__("" : "+r"(limit))
#define NOTHING __asm__ volatile("nop")
extern "C" __attribute__((visibility("hidden"))) void __stack_chk_fail() { for (;;) ; }
#endif
typedef const volatile unsigned char byte;

int state;
NOINLINE void fill(char *buffer) { for (int i = 0; i < 24; i++) buffer[i] = (char)(state + i); }
NOINLINE float scaled(int by, float number) { state += by; return number * (float)by; }

#ifdef _MSC_VER
// What the cookie of /GS and floating-point code need, without the C runtime.
extern "C" int _fltused = 1;
extern "C" unsigned long long __security_cookie = 0x2b992ddfa232;
extern "C" void __cdecl __security_check_cookie(unsigned long long) {}
extern "C" int __GSHandlerCheck(void *, void *, void *, void *) { return 1; }
#endif

// With a cookie: a buffer is on the stack.
EXPORT int guarded(int k, byte *p) {
    char buffer[24];
    int most = 255; HIDE(most);
    int x = *p, r = k;
    if (x > most) r = 9;
    fill(buffer);
    return r + buffer[k & 7];
}

// Both ways of the second test do nothing, and all it reads is a constant.
EXPORT int below_half(int k, byte *p, float number) {
    int most = 255; HIDE(most);
    int x = *p, r = k;
    if (x > most) r = 9;
    state = k;
    if ((int)(number * 0.5f) < k) NOTHING;
    return x + r;
}

// A number is returned: what the answered comparison read is what is left in
// the register of an integer.
EXPORT float doubled(byte *p, float *q) {
    int most = 255; HIDE(most);
    int x = *p;
    if (x > most) state = 1;
    return *q * 2.0f;
}

// The first way stores between the division and what is left to read it.
EXPORT int divided_first(unsigned a, unsigned b, int *p) {
    unsigned long long most = 0xffffffff; HIDE(most);
    unsigned x = a / b;
    *p = 3;
    if (x > most || x > 3) state = 4;
    return 1;
}

// Only the answered comparison reads `x`: the function takes it all the same.
EXPORT int only_compared(int k, byte *p, unsigned x) {
    unsigned long long most = 0xffffffff; HIDE(most);
    if (x > most) state = 4;
    return *p + k;
}

// `scaled` takes its number in XMM1 of Microsoft's convention, XMM0 of the
// other. Nothing makes the call.
EXPORT int not_scaled(int k, byte *p, float *q) {
    int most = 255; HIDE(most);
    int x = *p;
    if (x > most) *q = scaled(k, *q * 3.0f);
    return x + k;
}
