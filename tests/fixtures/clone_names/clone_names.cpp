// A function and the copies g++ makes of it, for tests/clone_names.rs.
#define NOINLINE __attribute__((noinline))
#define API extern "C" __attribute__((visibility("default")))

struct Pool { int count, state; int log[8]; };

// Its copy for a pool whose `count` was just cleared (.constprop).
static NOINLINE int take(Pool *p, int k) {
    if (p->count >= 0 && p->count < 8) p->log[p->count] = k;
    p->count++;
    return (k * 7 + p->state) % 5;
}
API int calls_take(Pool *p, int k) {
    p->count = 0;
    int a = take(p, k);
    if (a == 2) a = take(p, k ^ 3);
    return a;
}

// `m` is 31 at every call: the copy has no such parameter.
static NOINLINE int blend(const int *a, int n, int m) {
    int s = 0;
    for (int i = 0; i < n; i++) s = s * m + a[i];
    return s;
}
API int calls_blend(const int *a, int n) { return blend(a, n, 31) + 1; }

namespace part {
template <class T> static NOINLINE T steps(T a, int k, int m) {
    for (int i = 0; i < k; i++) a = a * m + 1;
    return a;
}
}
API int calls_steps(int a, int k) { return part::steps(a, k, 5) + 1; }

// The copy takes `p->state`, not `p` (.isra).
static NOINLINE int scaled(const Pool *p, int k, int) { return p->state * k + 3; }
API int calls_scaled(const Pool *p, int k) { return scaled(p, k, 9) + 1; }

// A function without a copy keeps its name.
struct Meter { int v; NOINLINE int read(int k, int m) const; };
NOINLINE int Meter::read(int k, int m) const {
    int r = v;
    for (int i = 0; i < k; i++) r = r * m + i;
    return r;
}
API int calls_read(const Meter *m, int k) { return m->read(k, 7) + 1; }
