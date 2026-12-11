/* Local functions whose callers decide the return type. */
#define EXPORT __attribute__((visibility("default")))
#define NOIPA __attribute__((noipa))
int g_n;
double g_d;
/* int, every caller ignores the result. */
static NOIPA int inc(int *p) { return ++*p; }
/* int, a min every caller ignores; RAX set for the return alone. */
static NOIPA long pick(long a, long b) { g_n = (int)a; return a < b ? a : b; }
/* int from a call, every caller ignores. */
static NOIPA int twice(int *p) { int r = inc(p); g_n += r; return r; }
/* double, computed and stored; callers read XMM0. */
static NOIPA double hd(double *p) { *p += 1.0; return *p; }
/* int and double candidates; callers read RAX. */
static NOIPA long ld(long *p, double *q) { *q *= 2.0; return *p += 1; }
/* double argument handed back; no caller reads. */
static NOIPA double same(double x) { g_n++; return x; }
EXPORT void drive(int *p, double *d, long *l) {
    inc(p); inc(p);
    pick(*l, 3);
    twice(p);
    g_d = hd(d) + hd(d);
    g_n = (int)ld(l, d);
    same(*d);
}
