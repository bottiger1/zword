/* System V passes a structure of two floats in one XMM register. */
#define NOINLINE __attribute__((noinline))
#define EXPORT extern "C" __attribute__((visibility("default")))
typedef unsigned long long u64;
struct Pair {
    float a, b;
};

extern "C" {
NOINLINE static u64 leaf(u64 a) { return a * 3 + 1; }
/* Reads both over a call. */
NOINLINE static u64 late(Pair p, u64 n) {
    return leaf(n + (p.a < 6.5f)) + (p.b < 5.5f);
}
NOINLINE static u64 early(Pair p, u64 n) {
    return n * 3 + (p.a < 6.5f) * 2 + (p.b < 5.5f);
}
NOINLINE static u64 single(float a, u64 n) { return n * 3 + (a < 6.5f) * 2; }
}

EXPORT u64 calls_early(float y, u64 n) { return early(Pair{y, y + 151.5f}, n) + 1; }
EXPORT u64 calls_late(float y, u64 n) { return late(Pair{y, y + 151.5f}, n) + 1; }
EXPORT u64 calls_single(float y, u64 n) { return single(y + 151.5f, n) + 1; }
