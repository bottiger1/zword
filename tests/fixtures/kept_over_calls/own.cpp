// Each `g_` has its one caller in the `f_` below it, which writes rax before
// it jumps there with the stack as at entry. In a stripped image only what
// the `g_` lacks tells it from a cold part: it never goes back into the `f_`.
#define NI __attribute__((noinline, noclone))
#define EX extern "C" __attribute__((visibility("default")))
#define HIDDEN __attribute__((visibility("hidden")))
extern "C" void step(int);
extern "C" void leave(int) noexcept;
HIDDEN int count;
HIDDEN long long sum;
HIDDEN int numbers[64];
struct Guard {
    int *p;
    ~Guard() { leave(*p); }
};
static NI void g_try(int *p, int n) {
    if (!p) return;
    try {
        step(n);
        numbers[n & 63] = *p;
    } catch (int e) {
        *p = e;
    } catch (...) {
        *p = -1;
    }
}
EX void f_try(int *p, int n) {
    sum = n * 3LL;
    if (n & 1) {
        count = n * 5;
        return g_try(p, n + 1);
    }
    g_try(p, n);
}
static NI void g_guard(int *p, int n) {
    if (n < 0) return;
    Guard g{p};
    step(n);
    step(*p);
}
EX void f_guard(int *p, int n) { sum = n * 7LL; g_guard(p, n); }
static NI unsigned long long g_flags() { return __builtin_ia32_readeflags_u64(); }
EX unsigned long long f_flags(int k) { count = k; return g_flags(); }
static NI void g_long(long double *p, int n) { if (!p) return; p[1] = *p * n; }
EX void f_long(long double *p, int n) { sum = n * 3LL; g_long(p, n); }
static NI void g_end(int *p, int n) {
    if (!p) return;
    numbers[n & 63] = *p;
    step(n);
}
EX void f_end(int *p, int n) {
    if (n < 0) return step(n + 9);
    sum = n * 3LL;
    g_end(p, n);
}
