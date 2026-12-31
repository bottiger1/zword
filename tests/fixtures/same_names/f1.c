#define FN __declspec(dllexport) __declspec(noinline)
int _fltused; __declspec(dllexport) int kept[4]; __declspec(dllexport) double keptd;
struct S; typedef int (*F)(struct S, int); 
struct S { int a, b, c; };
FN int f1_s(struct S s, int i) { return s.a * i + s.c + kept[1]; }
FN int f1_u(F f, int i) { struct S s = { i, 2, 3 }; return f(s, i); }
