/* The first double argument returned unchanged by code that never touches XMM0. */
#define EXPORT __attribute__((visibility("default")))
static int g_h;
int g_n;
EXPORT double a_id(double x) { return x; }
EXPORT double a_bump(double x) { g_h++; return x; }
EXPORT double a_bump_got(double x) { g_n++; return x; }
EXPORT double a_store(int *p, double x) { *p = 1; return x; }
EXPORT long a_mixed(long *p, double x) { (void)x; return *p += 2; }
EXPORT int get_h(void) { return g_h; }
static double g_d;
EXPORT double a_set(double v) { g_d = v; return v; }
EXPORT double a_set_p(double *p, double v) { *p = v; return v; }
EXPORT float a_fid(float x) { return x; }
EXPORT double a_call(double x) { extern void ext(void); ext(); return x; }
