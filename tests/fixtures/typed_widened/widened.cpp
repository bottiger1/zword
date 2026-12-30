// Signed parameters the code widens without their sign.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define APART extern "C" __declspec(noinline)
#define SHARED __declspec(dllexport)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#define APART extern "C" __attribute__((noinline, noclone))
#define SHARED __attribute__((visibility("default")))
#endif
typedef unsigned u32;
typedef unsigned long long u64;

struct Row {
    int a, b, c, d, e;
};
struct Table {
    Row *rows;
    int count;
};
SHARED volatile int seen = 0;
SHARED bool off = false;

APART int touch(int *p, int n) {
    p[0] = 3;
    return p[n & 1];
}
API void set_twice(Table *t, int n) {
    touch(&t->count, n);
    t->rows[(u32)n].d = 7;
    touch(&t->count, n);
    t->rows[(u32)n].e = n;
}
API u64 held_product(int *p, int n) {
    touch(p, n);
    u64 wide = (u32)n;
    touch(p, n + 1);
    return wide * 20;
}
API int below(int *p, int n, u64 limit) {
    touch(p, n);
    return (u32)n < limit ? 1 : 2;
}
API double as_double(int *p, int n) {
    touch(p, n);
    return (double)(u32)n;
}

// `drain` sets CL alone before it jumps to `common`.
APART int common(bool now) {
    seen = 1;
    int r = 0;
    if (now)
        r = seen;
    seen = 2;
    return now ? r : seen;
}
APART int drain() { return common(true); }
APART bool arrive(bool now) {
    if (!now) {
        seen = 3;
        return true;
    }
    if (off)
        drain();
    return true;
}
APART bool gone(bool now) {
    if (now)
        return true;
    seen = 4;
    return true;
}
API bool finish(bool first, bool second) {
    if (off && second)
        return true;
    arrive(first);
    gone(first);
    return true;
}
