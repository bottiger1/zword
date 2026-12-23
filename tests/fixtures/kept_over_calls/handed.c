// Arguments whose registers something reads after the call: the callee hands
// them back as they came (`ends`, `counted`, `same`), or the caller keeps the
// value there as well (`down`, `skips`). GCC and MSVC, with debug information.
#ifdef _MSC_VER
#define NI __declspec(noinline)
int _fltused;
#else
#define NI __attribute__((noinline, noclone))
#endif
long count;
struct couple { long first, second; };
static NI struct couple ends(long a, long b, long c) { struct couple r = { a, c }; return r; }
static NI struct couple counted(long a, long b, long c) { count++; struct couple r = ends(a, b, c); count++; return r; }
static NI double same(int *p, double x) { *p = 1; return x; }
static NI long down(long a, long b, long c) { if (a <= 0) return count; count += a; return down(a - 1, b, c) + 1; }
static NI int skips(int *p, double x) { return *p * 5; }
static NI int plain(int a, int b) { return a * 7 + b / 3; }
static NI double takes(int a, double x) { return a * x + 1.5; }

long second_of(long a) { struct couple r = counted(a, 5, 77); return r.second; }
long both_of(long *a) { struct couple r = counted(1, a[0], a[1]); a[2] = r.first; return r.second - 4; }
double same_and_one(int *p, double *q) { double r = same(p, q[1]); return r + 1; }
double same_twice(int *p, double x, double y) { double r = same(p, y); return r * x; }
long down_and_add(long *p) { long c = p[2]; long r = down(p[0], p[1], c); return r + c; }
double skipped(int *p, double *q) { double x = q[1]; int r = skips(p, x); return r + x; }
// `plain` has no such parameter: the number waits in XMM0 for `takes`.
double sum[2];
void waits(int a, int b, double *d) { sum[1] = takes(plain(a, b), d[1]); }
