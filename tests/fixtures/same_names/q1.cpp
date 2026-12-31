#define FN __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused; int _fltused;
struct S { double w; int id; int n; __declspec(noinline) int first(int i) { id = i; return n; } };
struct Base { long long u; int v; };
struct Dd : Base { int x; };
extern "C" FN int q1_a(S *s, int i) { return s->first(i) + s->n; }
extern "C" FN int q1_b(Dd *d, int i) { d->v = i; return d->x; }
