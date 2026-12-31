#define FN __declspec(dllexport) __declspec(noinline)
extern __declspec(dllexport) int kept[4];
struct S; typedef int (*F)(struct S, int); struct Tab { int k; F f; };
struct S { int a, b, c; };
FN int h2_s(struct S s, int i) { return s.a * i + s.b * s.c; }
FN int h2_c(struct S s) { return s.a + s.b * s.c; }
FN int h2_u(struct Tab *t, int i) { struct S s = { i, 2, 3 }; kept[1]++; return t->f(s, i) + h2_c(s) + h2_s(s, 4); }
FN struct S h2_m(int i) { struct S s = { i, 2, 3 }; return s; }
