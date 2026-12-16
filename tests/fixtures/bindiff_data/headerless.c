/* Read-only data that gold places in the executable segment, read from an
 * image whose section headers are removed (llvm-objcopy --strip-sections):
 * nothing says where the data ends. Built with -DV=1 and -DV=2, gcc -O2
 * -fPIC -ffunction-sections, linked by gold. Between the two, t_float's
 * constant and one entry of t_table's table change; t_plain reads nothing
 * and stays the same. */
#define N __attribute__((noinline, visibility("default")))
N int t_plain(int a) { return a * 7 + 1; }
#define U(x) __builtin_expect(!!(x), 0)
extern void log1(const char *s, int v) __attribute__((cold));
extern void abort_(int) __attribute__((cold, noreturn));
extern int ext(int);
/* t_cold: a change only in the cold part. */
N int t_cold(int a) {
    int r = ext(a);
    if (U(r < 0)) { log1("bad", r); abort_(V == 1 ? 7 : 8); }
    return r + 1;
}
/* t_hot: a change only in the hot part (control). */
N int t_hot(int a) {
    int r = ext(a);
    if (U(r < 0)) { log1("bad2", r); abort_(9); }
    return r + V;
}
/* Shared cold code (ICF with gold --icf=all): f1 and f2 have identical cold paths. */
N int f1(int a) { int r = ext(a) * 3; if (U(r < 0)) { log1("x", 0); abort_(V == 1 ? 5 : 6); } return r; }
N int f2(int a) { int r = ext(a + 1) * 5; if (U(r < 0)) { log1("x", 0); abort_(V == 1 ? 5 : 6); } return r; }
/* A split static function (fnsplit .part.N) with a cold block inside the split part. */
static int heavy(int *p, int n) {
    if (!p) return 0;
    int s = 0;
    for (int i = 0; i < n; i++) { s += p[i] * (i + 1); if (U(p[i] == 12345)) { log1("heavy", i); abort_(V == 1 ? 1 : 2); } }
    return s;
}
N int h1(int *p, int n) { return heavy(p, n) + 1; }
N int h2(int *p, int n) { return heavy(p, n) + 2; }
N int h3(int *p, int n) { return heavy(p, n) * 3; }
/* Read-only values. */
N double t_float(double x) { return x * (V == 1 ? 1.25 : 1.5); }
static const int masks[8] = { 1, 2, 4, 8, 16, 32, 64, V == 1 ? 128 : 129 };
N int t_table(int i) { return masks[i & 7]; }
/* A table of function pointers (relocated, .data.rel.ro): the order changes. */
static int ka(int x) { return ext(x) + 11; }
static int kb(int x) { return ext(x) + 22; }
static int (*const ops[2])(int) = { V == 1 ? ka : kb, V == 1 ? kb : ka };
N int t_ops(int i, int x) { return ops[i & 1](x); }
/* A table of string pointers: the order changes. */
static const char *const names[2] = { V == 1 ? "alpha" : "beta", V == 1 ? "beta" : "alpha" };
N const char *t_names(int i) { return names[i & 1]; }
/* A switch whose case-to-body mapping changes (same bodies). */
N int t_switch(int i, int x) {
    switch (i) {
    case 0: return ext(x + 100);
    case 1: return ext(x + 200);
    case 2: return ext(x + 300);
    case 3: return ext(x + 400);
#if V == 1
    case 4: return ext(x + 500);
    case 5: return ext(x + 600);
#else
    case 4: return ext(x + 600);
    case 5: return ext(x + 500);
#endif
    default: return 0;
    }
}
