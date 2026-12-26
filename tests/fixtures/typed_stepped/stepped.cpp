// Pointers stored in members of objects on the stack. See README.md.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#endif
typedef unsigned long long u64; typedef long long i64; typedef unsigned u32;
extern "C" int sink; int sink;
struct Point { float x, y, z; }; struct Tag { int t, u; }; struct Two : Point, Tag { int q; }; struct Emp {}; struct Der : Tag { int d; };
NI void mix(u64 v) { sink = (int)((u32)sink * 31u + (u32)v + 7u * (u32)(v >> 32)); }
// derived object into a pointer to its second base: as the compiler steps it, and unstepped
struct HT { int k; Tag *t; Point *p; }; NI int uh(HT *h) { sink += h->t->t + (h->p ? (int)h->p->x : 3); return h->k; }
EX int a0(Two *d) { HT h; h.k = 1; h.t = d; h.p = d; return uh(&h); }
EX int a1(Two *d) { HT h; h.k = 1; h.t = (Tag *)(void *)d; h.p = d; return uh(&h); }
EX int a2(Two *d, int n) { HT h; h.k = n; h.t = (Tag *)(void *)(d + 1); h.p = 0; return uh(&h); }
EX int a3(Two *d, int n) { HT h; h.k = n; h.t = (Tag *)(void *)&d[1].q; h.p = (Point *)&d->q; return uh(&h); }
NI Two *mkp(Two *d) { sink++; return d; } EX int a4(Two *d) { HT h; h.k = 1; h.t = (Tag *)(void *)mkp(d); h.p = 0; return uh(&h); }
EX int a5(Two *d) { HT h; h.k = 1; h.t = mkp(d); h.p = mkp(d); return uh(&h); }
EX int a6(Der *d) { HT h; h.k = 1; h.t = d; h.p = 0; return uh(&h); }
// smart pointers of one member
struct Obj { int refs, v; }; struct Ref { Obj *p; Ref(Obj *o) : p(o) { if (o) o->refs++; } Ref(const Ref &r) : p(r.p) { if (p) p->refs++; } ~Ref() { if (p) p->refs--; } Ref &operator=(Obj *o) { sink += 100; if (p) p->refs--; p = o; if (o) o->refs++; return *this; } Ref &operator=(const Ref &r) { sink += 1000; p = r.p; return *this; } };
NI int ur(const Ref &r) { sink += r.p ? r.p->refs * 3 + r.p->v : 1; return sink; }
EX int b0(Obj *o) { Ref r(o); return ur(r); }
struct HR { int k; Ref r; int m; HR(Obj *o) : k(1), r(o), m(2) {} }; NI int uhr(HR *h) { return ur(h->r) + h->k + h->m; }
EX int b1(Obj *o) { HR h(o); return uhr(&h); }
EX int b2(Obj *o, Obj *q) { HR h(o); int a = uhr(&h); h.r.p = q; return a + uhr(&h); }
struct Box { Ref a, b; Box(Obj *x, Obj *y) : a(x), b(y) {} }; NI int ub(Box *b) { return ur(b->a) * 3 + ur(b->b); }
EX int b3(Obj *x, Obj *y) { Box b(x, y); return ub(&b); }
// unions, references, function and member pointers
union U { Obj *o; u64 n; double d; }; struct HU { int k; U u; }; NI int uu(HU *h) { if (h->k & 1) mix(h->u.n); else sink += h->u.o->v; return h->k; }
EX int c0(Obj *o) { HU h; h.k = 2; h.u.o = o; return uu(&h); } EX int c1(int n) { HU h; h.k = 1; h.u.n = (u64)(i64)n; return uu(&h); }
struct HA { int k; union { Obj *o; u64 n; int half[2]; }; int *z; }; NI int ua(HA *h) { if (h->k & 1) mix(h->n); else sink += h->o->v; mix(h->z ? *h->z : 9); return h->k; }
EX int c2(Obj *o) { HA h; h.k = 2; h.o = o; h.z = &o->refs; return ua(&h); } EX int c3(int n) { HA h; h.k = 1; h.n = (u32)n; h.z = 0; return ua(&h); }
EX int c4(int n, Obj *o) { HA h; h.k = 1; h.o = o; h.half[0] = n; h.half[1] = n + 1; h.z = &o->v; return ua(&h); }
struct HF { int k; Obj &r; int *&rp; int (*f)(int); }; NI int uf(HF *h) { sink += h->r.v + *h->rp; return h->k + (h->f ? h->f(h->k) : 0); }
NI int fn(int a) { sink ^= a; return a * 2; } EX int d0(Obj *o, int *p) { HF h = {3, *o, p, fn}; return uf(&h); }
struct Vx { int a, b; NI int m(int k) { return a * k + b; } NI int n(int k) { return b - k; } }; struct HM { int k; int (Vx::*pm)(int); Obj *o; int Vx::*pd; };
NI int um(HM *h, Vx *v) { return (v->*h->pm)(h->k) + (h->o ? h->o->v : 4) + v->*h->pd; } EX int d1(Vx *v, Obj *o, int k) { HM h; h.k = k; h.pm = k > 1 ? &Vx::m : &Vx::n; h.o = o; h.pd = &Vx::b; return um(&h, v); }
// const and volatile members, arrays, pointers to pointers, values of every width
struct HC { Obj *const c; const Obj *volatile v; Obj **pp; }; NI int uc(HC *h) { sink += h->c->v + h->v->refs + (h->pp ? (*h->pp)->v : 0); return sink; }
EX int e0(Obj *o, Obj *q) { HC h = {o, q, 0}; return uc(&h); } EX int e1(Obj *o, Obj *q) { HC h = {o, q, &q}; return uc(&h); }
struct HV { void *a[4]; int n; }; NI int uv(HV *h) { for (int i = 0; i < h->n; i++) mix((u64)h->a[i]); return h->n; }
EX int f0(int k, u32 u, i64 l) { HV h; h.a[0] = (void *)(i64)k; h.a[1] = (void *)(u64)u; h.a[2] = (void *)l; h.a[3] = (void *)(l * 3 + k); h.n = 4; return uv(&h); }
EX int f1(double d, float f, u64 l) { HV h; h.a[0] = (void *)*(u64 *)&d; h.a[1] = (void *)(i64)f; h.a[2] = (void *)(u64)*(u32 *)&f; h.a[3] = (void *)(l >> 7); h.n = 4; return uv(&h); }
EX int f2(signed char c, short s, bool b, int k) { HV h; h.a[0] = (void *)(i64)c; h.a[1] = (void *)(i64)s; h.a[2] = (void *)(u64)b; h.a[3] = (void *)(u64)(k < 3); h.n = 4; return uv(&h); }
EX int f3(int k, u32 u) { HV h; h.a[0] = (void *)(i64)(int)((u32)k * u); h.a[1] = (void *)(u64)((u32)k + u); h.a[2] = (void *)(i64)(int)(0u - (u32)k); h.a[3] = (void *)~(i64)k; h.n = 4; return uv(&h); }
// a virtual class on the stack; a frame object used twice; exchanged pointers
struct Vt { virtual int g() { return k; } int k; Obj *o; Vt(Obj *p) : k(2), o(p) {} }; NI int uw(Vt *v) { return v->g() + (v->o ? v->o->v : 1); } EX int g0(Obj *o) { Vt v(o); return uw(&v); }
struct HP { Obj *a, *b; }; NI int up(HP *h) { sink = sink * 5 + h->a->v * 2 + h->b->v; return sink; } EX int g1(Obj *o, Obj *q) { HP h = {o, q}; int r = up(&h); Obj *t = h.a; h.a = h.b; h.b = t; return r + up(&h); }
EX int g2(Obj *o, int n) { HP h = {o, o}; for (int i = 0; i < (n & 3); i++) { h.a = o + (i & 1); h.b = h.a; up(&h); } return sink; }
// the same store through a pointer; a field of the class; reinterpret_cast of a parameter; a polymorphic class over a plain one
EX int p0(HT *h, Two *d) { h->t = (Tag *)(void *)mkp(d); return sink; }
EX int p1(Two *d, int n) { HT h; h.k = n; h.p = 0; h.t = reinterpret_cast<Tag *>(d); return uh(&h); }
struct Ob { int a; Two *w; }; EX int p2(Ob *o, int n) { HT h; h.k = n; h.p = 0; h.t = reinterpret_cast<Tag *>(o->w); return uh(&h); }
struct Pl { int a, b; }; struct Vi : Pl { virtual int g() { return a; } int c; }; struct HW { int k; Pl *p; }; NI int uvi(HW *h) { sink += h->p->a; return h->k; } NI Vi *mkv(Vi *v) { sink++; return v; }
EX int p3(Vi *v) { HW h; h.k = 2; h.p = (Pl *)(void *)mkv(v); return uvi(&h); }
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
