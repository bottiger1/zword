#define FN __declspec(dllexport) __declspec(noinline)
struct S { int a, b, c; int second(int i); static S *make(int i); };
struct Base { int m, n; };
struct Ee : Base { int y; };
__declspec(noinline) int S::second(int i) { b = i; return c; }
S pool[4];
__declspec(noinline) S *S::make(int i) { return &pool[i]; }
extern "C" FN int q2_a(S *s, int i) { return s->second(i) + s->a; }
extern "C" FN int q2_b(int i) { S *s = S::make(i); s->c = i; return s->b; }
extern "C" FN int q2_c(Ee *e, int i) { e->n = i; return e->y + e->m; }
extern "C" FN int q2_d(S &s, S *const *t, int i) { s.b = i; return t[i]->c; }
