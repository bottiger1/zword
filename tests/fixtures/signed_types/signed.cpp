// Numbers of 32 bits the code reads signed, unsigned and by their bits.
#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define X extern "C" __attribute__((visibility("default"), noinline))
#endif
typedef unsigned u32;
typedef long long i64;
typedef unsigned long long u64;

X int less(int a, int b) { return a < b; }
X int below(u32 a, u32 b) { return a < b; }
// 0x80000000 is the least int: neither parameter may be read without a sign.
X int clamp(int a, int low, int high) { return a < low ? low : a > high ? high : a; }
X float weight(int a) { return (float)a; }
X float unsigned_weight(u32 a) { return (float)a; }
X int ratio(int a, int b) { return a / b; }
X u32 unsigned_ratio(u32 a, u32 b) { return a / b; }
X int half(int a) { return a >> 1; }
X u32 unsigned_half(u32 a) { return a >> 1; }
X i64 widened(int a, int *p) { *p = a; return a; }
X u64 unsigned_widened(u32 a, u32 *p) { *p = a; return a; }

// A counter from below zero: the test and the step are of an int.
X void fill(int *p, int from, int to) {
    for (int i = from; i < to; i++) p[(u64)(i64)i & 63] = to;
}
// The same bits: as an int in the test, as an u32 in the product, the shift
// and the quotient, which are other numbers below zero.
X u32 both(int a, int b, u32 *p) {
    p[0] = (u32)a * 3;
    p[1] = (u32)a >> 3;
    p[2] = (u32)a / 7;
    return a < b;
}
// A sum with an int that may wrap is one of u32.
X int wraps(int a, int b, int *p) {
    p[0] = (int)((u32)a + (u32)b);
    return a < b;
}
// Bytes and halves have a sign of their own.
X int bytes(signed char a, signed char b) { return a < b; }
X int halves(short a, short b) { return a < b; }
// The number is given on whole: no reader says how the callee takes it.
extern "C" u64 (*sink)(u64);
u64 (*sink)(u64);
X u64 passed(int a) { return a < 5 ? sink((u32)a) : sink((u64)(i64)a); }
// 0x80000000 / -1 traps; a number divided by a constant does not.
X int tenth(int a) { return a / 10 + (a < 100); }
X int rest(int a, int b) { return a < b ? a % 8 : b; }
// A volatile load is done once each time.
X int polled(volatile int *p) {
    int v = *p;
    while (v < 0) v = *p;
    return v;
}
X int longest(const int *p, int n) {
    int best = 0;
    for (int i = 0; i < n; i++) {
        int run = p[i];
        if (run > best) best = run;
    }
    return best;
}
// The divisor and the rest change places: they are ints, all or none.
X int divisor(int a, int b) {
    if (a < b) { int t = a; a = b; b = t; }
    while (b != 0) {
        int rest = a % b;
        if (rest >= b) return -1;
        a = b;
        b = rest;
    }
    return a;
}
