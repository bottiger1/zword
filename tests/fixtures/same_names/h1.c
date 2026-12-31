#define FN __declspec(dllexport) __declspec(noinline)
int _fltused; __declspec(dllexport) int kept[4];
struct S; typedef int (*F)(struct S, int); 
struct S { double w; int id; int n; };
FN int h1_s(struct S s, int i) { return s.id * i + s.n + (int)s.w; }
FN int h1_u(F f, int i) { struct S s = { i, 2, 3 }; return f(s, i) + h1_s(s, 2); }
