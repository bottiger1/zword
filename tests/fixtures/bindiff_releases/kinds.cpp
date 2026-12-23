// Three builds of one library: LEVEL 0 without the log line, 1 with it, 2 with
// it and one more change in every function but k_same. None of those has all
// of its change at level 1, whatever the change is made of.
#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#include <math.h>
#else
#define X extern "C"
#define NI __attribute__((noinline))
#include <math.h>
#endif
struct S { int a, b, c, d; long long e, f; float x, y, z, w; S *n; };
X NI int say(const char *t, int v);
X NI int one(int v); X NI int two(int a, int b); X NI void put(S *p, int v); X NI void risky(int v);
extern "C" int g_sink; int g_sink = 5;
X NI int say(const char *t, int v){ g_sink += t[0] * v; return g_sink; }
X NI int one(int v){ g_sink ^= v * 3; return g_sink; }
X NI int two(int a, int b){ g_sink -= a * 5 ^ b; return g_sink; }
X NI void put(S *p, int v){ g_sink += v; p->n = p; }
X NI void risky(int v){ g_sink += v; if (g_sink == 1234567) throw 5; }
#define N2 (LEVEL >= 2)
#if LEVEL >= 1
#define LOG(p) do { if ((p)->d == 77) return say("early", (p)->c); } while (0)
#else
#define LOG(p) do {} while (0)
#endif
// Only the log line.
X int k_same(S *p, S *q){ LOG(p); return one(p->a) + two(p->b, q->c); }
X int k_args(S *p, int a, int b){ LOG(p); return N2 ? two(b, a) : two(a, b); }
X int k_bound(S *p, int n){ LOG(p); int s = 0; for (int i = 0; N2 ? i <= n : i < n; i++) s += one(i); return s; }
X int k_check(S *p, int n){ LOG(p); if (N2 ? n >= p->b : n > p->b) return one(n); return two(n, 9); }
X int k_andor(S *p, int m){ LOG(p); return one(N2 ? (p->a | m) : (p->a & m)); }
X int k_addxor(S *p, int m){ LOG(p); return one(N2 ? (p->a ^ m) : (p->a + m)); }
X int k_clear(S *p, int m){ LOG(p); one(m); p->b = N2 ? m : 0; return two(m, 9); }
X int k_first(S *p, S *q){ LOG(p); return one(N2 ? q->a : p->a) + two(p->b, q->c); }
X int k_which(S *p, S *q){ LOG(p); return one(p->a) + two(N2 ? q->b : p->b, q->c); }
X int k_member(S *p, S *q){ LOG(p); one(p->a); one(q->a); one(N2 ? p->c : p->b); return two(q->b, 4) + one(N2 ? q->c : q->d); }
X int k_member2(S *p, S *q){ LOG(p); one(p->a); one(q->a); return two(p->b, 4) + two(N2 ? q->e : q->f, 4); }
X int k_member3(S *p, S *q){ LOG(p); one(q->a); one(p->a); return two(q->b, 4) + two(N2 ? p->e : p->f, 4); }
X int k_float(S *p, S *q){ LOG(p); if (N2 ? p->x <= q->x : p->x < q->x) return one(p->a); return two(p->b, 9); }
X int k_max(S *p, int a){ LOG(p); int m = N2 ? (a > p->b ? a : p->b) : (a < p->b ? a : p->b); return one(m); }
X int k_sign(S *p, unsigned a){ LOG(p); return one(N2 ? (int)a >> (p->b & 31) : (int)(a >> (p->b & 31))); }
X int k_char(S *p, signed char *t){ LOG(p); return one(N2 ? (int)(unsigned char)t[0] : (int)t[0]); }
X int k_ret(S *p, int a){ LOG(p); int r = one(a); two(a, r); return N2 ? a : r; }
X int k_catch(S *p, int a){ LOG(p); try { risky(a); } catch (int v) { if (N2) say("failed badly", v); else one(v); return 3; } return two(a, 1); }
X int k_catch2(S *p, int a){ LOG(p); try { risky(a); } catch (int v) { return N2 ? 4000 : 3000; } return two(a, 1); }
struct G { int v; NI ~G(); }; NI G::~G(){ g_sink -= v; }
X int k_unwind(S *p, int a){ LOG(p); G g; g.v = a; risky(a); return two(a, 1); }
X int k_limit(S *p, int a){ LOG(p); if (a < (N2 ? 41 : 40)) return one(a); return two(a, 1); }
X int k_store(S *p, int a){ LOG(p); one(a); if (N2) p->c = a; else p->b = a; return two(a, 1); }
X int k_ptr(S *p, S *q){ LOG(p); one(1); if (N2) p->n = q; else q->n = p; return two(1, 1); }
X int k_swapif(S *p, int a, int b){ LOG(p); if (N2 ? a > b : a < b) return one(a); return two(a, 1); }
X int k_loop(S *p, int n){ LOG(p); int s = 0; for (int i = 0; i < n; i++) { if (N2 && i == p->a) continue; s += one(i); } return s; }
X int k_call(S *p, int n){ LOG(p); return N2 ? one(n) : two(n, n); }
