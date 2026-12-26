// Callees that ignore their argument, under link-time code generation: cl
// does not load it, and XMM0 still holds what an earlier call returned.
extern "C" int _fltused; int _fltused;
#define NI __declspec(noinline)
#define E extern "C" __declspec(dllexport)
struct G { float (*rd)(G *, int); float f; double d; };
extern "C" {
long ticks;
NI void igf(float x) { ticks++; }
NI int igr(float x) { return ticks; }
NI void igd(double x) { ticks += 2; }
NI float same(float x) { return x; }
}
E int store(G *g)  { float n = g->rd(g, 1); igf(6.0f); g->f = n; return 1; }
E int two(G *g)    { float n = g->rd(g, 1); igf(1.0f); igf(2.0f); g->f = n; return igr(8.0f) + (n > 1.0f); }
E int wide(G *g)   { float n = g->rd(g, 1); igd(8.0); g->f = n; return 1; }
E int right(G *g)  { float n = same(g->rd(g, 1)); g->f = n; return 1; }
