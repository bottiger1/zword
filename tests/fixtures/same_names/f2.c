#define FN __declspec(dllexport) __declspec(noinline)
extern __declspec(dllexport) int kept[4]; extern __declspec(dllexport) double keptd;
struct S; typedef int (*F)(struct S, int); struct Tab { int k; F f; int (*g)(int, struct S, int); };
struct S { int a, b; };
FN int f2_a(int i, struct S s) { kept[2] = i; return s.a; }
FN int f2_b(struct S s, int i) { return s.a; }
FN int f2_c(struct S s) { return s.a + s.b; }
FN int f2_d(struct S s, int i) { kept[1]++; return kept[0] + i; }
FN int f2_e(int i, struct S s, int j) { kept[3] = s.b; return s.a * i + j; }
FN int f2_f(struct S s, double d) { keptd = d; return s.a; }
FN int f2_g(struct S s, int i) { s.a += i; s.b *= i; kept[1] = s.a; return s.b; }
FN int f2_h(struct Tab *t, int i, int j) { struct S s; s.a = i; s.b = j; return t->f(s, i) + t->g(j, s, i); }
FN int f2_i(int a, int b, int c, int d, struct S s, int i) { return s.a * i + s.b + a; }
FN int f2_j(struct S s, struct S t, int i) { struct S u; u = i > 3 ? s : t; kept[0] = u.a; return u.b; }
FN int f2_k(int x) { struct S s = { x, x }; return f2_i(1, 2, 3, 4, s, x) + f2_c(s) + f2_e(x, s, 3); }
FN int f2_l(struct S s, int i) { return f2_b(s, i + 1) + 1; }
FN int f2_m(struct S s, int i) { return f2_b(s, i + 1); }
FN struct S f2_r(int i) { struct S s; s.a = i; s.b = 2; kept[0] = i; return s; }
FN int f2_t(int x) { struct S s = f2_r(x); return s.a + s.b; }
