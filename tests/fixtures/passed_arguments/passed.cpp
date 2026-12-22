// What a call is given: floating-point arguments through functions that hand
// them on, a value beside the registers of the arguments that is none, and
// the width of a constant returned in an expression. See build.sh.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define API extern "C" __declspec(dllexport)
extern "C" __declspec(dllimport) void free(void *);
#else
#define NI __attribute__((noinline))
#define API extern "C" __attribute__((visibility("default")))
#endif
typedef unsigned long long u64;
typedef unsigned int u32;
volatile u64 state[64];
volatile double level;

// Compares both numbers.
NI static u64 above(u64 a, double x, double y) {
    return (a * 5 + (x < 3.5)) * 7 + (y < 3.5) + state[1];
}
// Takes one number and only hands it on, as the second of the callee.
NI static u64 hands_on(u64 a, double x) {
    return above(a + 1, 8.0, x) ^ a;
}
// d stays in XMM0 and is read before the call: it is the argument.
API u64 read_and_passed(u64 a, double d) {
    level = d * 0.5;
    return hands_on(a, d) + a;
}
// The same register, set and read before the call.
API u64 set_and_passed(const double *p, u64 a) {
    double d = p[1];
    level = d * 0.5;
    return hands_on(a, d) + a;
}

// Reads its third number behind a switch the analysis may not see through.
NI static u64 three(double x, double y, double z) {
    u64 s = 35 + (x < 3.5);
    switch ((u64)(y < 3.5) & 7) {
    case 0: s += 617; break;
    case 1: s += 281; break;
    case 2: s += 478; break;
    case 3: s += 954; break;
    case 4: s += 208; break;
    case 6: s += 804; break;
    case 7: s += 813; break;
    default: s ^= 9;
    }
    return s * 5 + (z < 3.5) + state[2];
}
// Three numbers, the first and the third the same.
API u64 same_first_and_third(double d) {
    return three(2.5, d, 2.5) + 1;
}

// A constant on two paths, doubled at 64 bits on both.
API u64 doubled(u32 a, short b) {
    u64 s = 4294967280u;
    switch (a & 3) {
    case 0: break;
    case 1: s += (u64)b; break;
    case 2: s = b; break;
    default: s ^= 7;
    }
    return (s - 1) * 2;
}
// A constant or a product, plus a 32-bit number, at 64 bits.
API u64 plus_wide(u32 a, u32 b) {
    u64 s = 280;
    if (a & 1)
        s = (u64)((a << 2) ^ 47) * 5;
    return s + b;
}

// p[1] was compared and is not the call's to take; the callee is unknown.
API u64 compared(u64 (**f)(u64), const u64 *p) {
    u64 n = p[1];
    if (n < 100)
        return 1;
    return (*f)(p[0]) + 3;
}

// Leaves the registers of its parameters as they are.
NI static void notes(u64 a, u64 b, u64 c) {
    state[4] = a;
    state[5] = b;
    state[6] = c;
}
// The 7 is for the first call; the second takes two arguments.
API u64 carried(u64 (*f)(u64, u64), u64 a, u64 b) {
    notes(a, b, 7);
    return f(a, b) + 1;
}

#ifdef _MSC_VER
// One frame with an object to destroy: the exception state lies where a
// fifth argument would.
struct Held { void *memory; ~Held() { free(memory); } };
API int four_in_a_guard(void *(*f)(int, int, int, int), int (*g)(int), int a) {
    Held held{f(a, 2, 3, 4)};
    return g(a) + 1;
}
// Five arguments: the state lies above them.
API int five_in_a_guard(void *(*f)(int, int, int, int, int), int (*g)(int), int a) {
    Held held{f(a, 2, 3, 4, 5)};
    return g(a) + 1;
}
// A fifth argument that is -2, without an exception state.
API int minus_two(int (*f)(int, int, int, int, long long), int a) {
    return f(a, 2, 3, 4, -2) + 1;
}
#endif
