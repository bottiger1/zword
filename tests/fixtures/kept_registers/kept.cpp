// Calls between which an argument register stays as it is, because the
// compiler sees that the function called in between leaves it alone (gcc's
// -fipa-ra, MSVC within one unit). Each function's comment says what the
// source passes. See build.sh.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define API extern "C" __declspec(dllexport)
#else
#define NI __attribute__((noinline))
#define API extern "C" __attribute__((visibility("default")))
#endif
typedef unsigned long long u64;
#ifdef _MSC_VER
extern "C" { int _fltused; }
#endif
volatile u64 state[64];

NI static u64 leaf(u64 a, u64 b, u64 c, u64 d) {
    state[3] = a;
    state[4] = b;
    state[5] = c;
    state[6] = d;
    return a ^ (b * c);
}

// Uses RAX only.
NI static void quiet() {
    u64 v = state[1];
    state[2] = v;
}

// Uses RAX only, and so does all it calls.
NI static void quiet_too() {
    u64 v = state[1];
    state[2] = v;
    quiet();
}

// A chain of calls, longer than a summary follows.
NI static void t0() { state[7] = state[1] + 1; }
NI static void t1() { t0(); state[8] = state[1] + 1; }
NI static void t2() { t1(); state[9] = state[1] + 2; }
NI static void t3() { t2(); state[10] = state[1] + 3; }
NI static void t4() { t3(); state[11] = state[1] + 4; }
NI static void t5() { t4(); state[12] = state[1] + 5; }
NI static void t6() { t5(); state[13] = state[1] + 6; }
NI static void t7() { t6(); state[14] = state[1] + 7; }
NI static void t8() { t7(); state[15] = state[1] + 8; }
NI static void t9() { t8(); state[16] = state[1] + 9; }

// Read all four parameters, after a call.
NI static u64 after_one(u64 a, u64 b, u64 c, u64 d) {
    quiet();
    return leaf(a, b, c, d);
}
NI static u64 after_two(u64 a, u64 b, u64 c, u64 d) {
    quiet_too();
    return leaf(a, b, c, d);
}
NI static u64 after_many(u64 a, u64 b, u64 c, u64 d) {
    t9();
    return leaf(a, b, c, d);
}

// Reads three; the call overwrites the register of the fourth.
NI static u64 busy(u64 a, u64 b, u64 c, u64 d) {
    state[20] = d * 5 + a;
    state[21] = d ^ b;
    return d + c;
}
NI static void drops(u64 a, u64 b, u64 c, u64 d) {
    state[17] = a;
    state[18] = b;
    state[19] = busy(b, a, c, state[1]);
}

// callee(p[0], p[1], p[3], n): the fourth value is compared before the call,
// and is an argument all the same.
#define CALLS(name, callee)                                                    \
    API u64 name(const u64 *p) {                                               \
        u64 n = p[2];                                                          \
        if (n < 100)                                                           \
            return 1;                                                          \
        callee(p[0], p[1], p[3], n);                                           \
        return 3;                                                              \
    }                                                                          \
    API u64 name##_other(const u64 *p, u64 a, u64 b, u64 c) {                  \
        callee(p[0], b, a, c + 1);                                             \
        return 3;                                                              \
    }
CALLS(calls_one, after_one)
CALLS(calls_two, after_two)
CALLS(calls_many, after_many)
CALLS(calls_drops, drops)

// Functions of one name: the first reads one parameter, the second two.
NI static void take(u64 a) { state[30] = a; }
NI static void take(u64 a, const u64 *b) {
    state[31] = a;
    state[32] = *b;
}

// take(w[3], q) above 100, and take(w[1]), where q is left over.
API u64 overloads(const u64 *w) {
    const u64 *q = (const u64 *)w[2];
    u64 n = *q;
    if (n > 100)
        take(w[3], q);
    else
        take(w[1]);
    return 1;
}

typedef void (*Five)(u64, u64, u64, u64, u64);
Five volatile five_hook;

NI static u64 seven(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g) {
    state[40] = a + b;
    state[41] = c + d;
    return state[42] = e + f + g;
}
NI static void five(u64 a, u64 b, u64 c, u64 d, u64 e) {
    five_hook(a, b, c, d, e);
}

// five(state[1], 3, 4, d, p): D stays in its register over both calls.
API u64 fourth_stays(u64 p, u64 q, u64 c, u64 d) {
    seven(p, q, c, d, 5, 6, 7);
    quiet_too();
    five(state[1], 3, 4, d, p);
    return 7;
}

// seven(1, 2, 3, d, 5, 6, 7), then five(1, 2, 3, d, 5).
API u64 five_after_five(u64 a, u64 b, u64 c, u64 d) {
    seven(1, 2, 3, d, 5, 6, 7);
    quiet_too();
    five(1, 2, 3, d, 5);
    return 7;
}

// five(1, 2, 3, d, state[1]).
API void fourth_stays_plainly(u64 a, u64 b, u64 c, u64 d) {
    quiet();
    five(1, 2, 3, d, state[1]);
}

typedef void (*One)(u64);
One volatile one_hook;
NI static void one(u64 a) {
    state[44] = a;
    one_hook(a);
}

// one(state[1]) after a call of code the compiler does not see, before
// which it gives up every register: one argument.
API u64 one_after(u64 p) {
    seven(p, state[1], state[2], state[3], 5, 6, 7);
    one_hook(p);
    one(state[1]);
    return 7;
}

// one(state[1]) after a call that leaves the registers alone: the code does
// not tell whether they still hold arguments.
API u64 one_after_quiet(u64 p) {
    seven(p, state[1], state[2], state[3], 5, 6, 7);
    quiet_too();
    one(state[1]);
    return 7;
}
