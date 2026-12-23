// Calls beside registers that hold a value no source argument put there.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) NI
#else
#define NI __attribute__((noinline))
#define EX extern "C" __attribute__((noinline, visibility("default")))
#endif
typedef unsigned long long u64;

#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
extern "C" {
#ifdef _MSC_VER
__declspec(dllexport)
#endif
volatile int state[16];
}

// `f` has the third position, which on Microsoft x64 is XMM2: R8 holds
// nothing of `mixed`, and neither do R8 and XMM3 at the calls of `less`.
NI static u64 triple(u64 a) { return a * 3 + 1; }
NI static u64 less(u64 n, double x) { return n + (x < 2.0); }
NI static u64 take(u64 n, float b, float c, double a) {
    u64 s = triple(n + (a < 4.0));
    if (c < 1.0f) s += 100;
    return s * 3 + (b < 1.0f);
}
EX u64 mixed(double d, u64 n, float f) {
    u64 s = less(n, d) * 5;
    s += less(s, d * 2.0);
    return take(s, f, f, d) + s;
}

// A call through a pointer: two arguments, moved for the call.
typedef int (*Two)(int, int);
EX int through(Two any, int a, int b) {
    state[1] = b;
    return any(a, b) + 1;
}

#ifndef _MSC_VER
#define SHOWN __attribute__((noipa, visibility("default")))
// C++ symbols: they say how many parameters each function takes.
SHOWN int nothing() { return state[2]; }
SHOWN int asks_nothing(int a, int b) {
    state[3] = a;
    return nothing() + b;
}

// `b` and `c` are still in their registers at the call; `first` takes one.
SHOWN int first(int a) { return state[a]; }
SHOWN int asks_first(int a, int b, int c) {
    state[4] = b + c;
    return first(a) + 1;
}

// Two parameters: RDX to R9 hold nothing `hands_on` received.
SHOWN int hands_on(Two any, int a) {
    state[5] = a;
    return any(a, 7);
}
#endif
