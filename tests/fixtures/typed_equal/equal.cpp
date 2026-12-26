// Places that differ from the parameter in one part of their type. See README.md.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#endif
typedef unsigned long long u64; typedef long long i64; typedef unsigned u32;
extern "C" int sink; int sink;
struct Point { float x, y, z; }; struct Tag { int t, u; }; struct Two : Point, Tag { int q; };
NI int cn(const Point &p) { sink++; return (int)p.x + 1; } NI int cn(Point &p) { p.x += 1; return (int)p.x + 100; } NI int cn(volatile Point &p) { p.x += 2; return (int)p.x + 1000; } NI int cn(const volatile Point &p) { sink += 5; return (int)p.x + 5000; }
// all four qualifications of a member, of its object, and of a typedef
typedef volatile Point VP; typedef const Point KP; typedef const volatile Point KVP; struct Q4 { int k; struct { Point a; } n; struct A1 { VP a; } v; struct A2 { KP a; } c; struct A3 { KVP a; } cv; volatile struct A4 { Point a; int z; } w; };
EX int a0(Q4 *s) { return cn(s->n.a); } EX int a1(Q4 *s) { return cn(s->v.a); } EX int a2(Q4 *s) { return cn(s->c.a); } EX int a3(Q4 *s) { return cn(s->cv.a); } EX int a4(Q4 *s) { return cn(s->w.a); }
EX int a5(Q4 *s) { return cn((const Point &)s->v.a); } EX int a6(Q4 *s) { return cn((Point &)s->v.a); } EX int a7(Q4 *s) { return cn((Point &)s->c.a); } EX int a8(Q4 *s) { return cn((const volatile Point &)s->c.a); } EX int a9(Q4 *s) { return cn((volatile Point &)s->n.a); }
EX int b0(const Q4 *s) { return cn(s->n.a); } EX int b1(volatile Q4 *s) { return cn(s->n.a); } EX int b2(volatile Q4 *s) { return cn((Point &)s->n.a); } EX int b3(const volatile Q4 *s) { return cn(s->n.a); } EX int b4(Q4 *s) { return cn((Point &)s->w.a); } EX int b5(Q4 *s) { return cn((const Point &)s->w.a); }
// one name twice, anonymous types, nested classes, templates with default arguments
namespace n1 { struct S { float a, b, c; }; struct W { S s; int n; }; } namespace n2 { struct S { float a, b, c; }; struct W { S s; int n; }; }
NI int sm(const n1::S &s) { sink++; return (int)s.a + 1; } NI int sm(const n2::S &s) { sink++; return (int)s.a + 200; } NI int sm(n1::S &s) { return (int)s.a + 3000; } NI int sm(n2::S &s) { return (int)s.a + 40000; }
EX int c0(n1::W *w) { return sm(w->s); } EX int c1(n1::W *w) { return sm((n2::S &)w->s); } EX int c2(n2::W *w) { return sm(w->s); } EX int c3(n2::W *w) { return sm((const n1::S &)w->s); } EX int c4(n2::W *w) { return sm((const n2::S &)w->s); }
typedef struct { float x, y; } An; typedef struct { float x, y; } Bn; struct Wa { An a; int n; }; struct Wb { Bn a; int n; };
NI int an(An &a) { return (int)a.x + 1; } NI int an(Bn &a) { return (int)a.x + 100; } EX int d0(Wa *w) { return an(w->a); } EX int d1(Wa *w) { return an((Bn &)w->a); } EX int d2(Wb *w) { return an(w->a); } EX int d3(Wb *w) { return an((An &)w->a); }
struct O1 { struct In { float x, y; }; In i; int n; }; struct O2 { struct In { float x, y; }; In i; int n; }; NI int in(O1::In &a) { return (int)a.x + 1; } NI int in(O2::In &a) { return (int)a.x + 100; }
EX int e0(O1 *o) { return in(o->i); } EX int e1(O1 *o) { return in((O2::In &)o->i); } EX int e2(O2 *o) { return in(o->i); } EX int e3(O2 *o) { return in((O1::In &)o->i); }
template <class T> struct Al { int z; }; template <class T, class A = Al<T>> struct Ve { T v; int n; }; struct Vh { Ve<int> v; int n; }; struct Vg { Ve<int, int> v; int n; };
NI int te(Ve<int> &v) { return v.n + 1; } NI int te(Ve<int, int> &v) { return v.n + 100; } NI int te(const Ve<int> &v) { return v.n + 2000; }
EX int f0(Vh *h) { return te(h->v); } EX int f1(Vh *h) { return te((Ve<int, int> &)h->v); } EX int f2(Vh *h) { return te((const Ve<int> &)h->v); } EX int f3(Vg *h) { return te(h->v); } EX int f4(Vg *h) { return te((Ve<int> &)h->v); }
// arrays, enum against integer, pointers, widths of one size
struct Ar { int v[3]; int n; }; struct Ac { const int v[3]; int n; }; NI int ar(int (&a)[3]) { return a[1] + 1; } NI int ar(const int (&a)[3]) { return a[1] + 100; } NI int ar(int (&a)[4]) { return a[1] + 3000; }
EX int g0(Ar *a) { return ar(a->v); } EX int g1(Ar *a) { return ar((const int (&)[3])a->v); } EX int g2(Ar *a) { return ar((int (&)[4])a->v); } EX int g3(Ac *a) { return ar(a->v); }
enum E1 { X1 = 1 }; enum E2 { X2 = 2 }; struct Eh { E1 e; int n; }; struct Ih { int e; long l; unsigned u; }; NI int en(E1 &e) { return e + 1; } NI int en(int &e) { return e + 100; } NI int en(E2 &e) { return e + 2000; } NI int en(unsigned &e) { return e + 30000; } NI int en(long &e) { return e + 400000; } NI int en(const int &e) { return e + 5000000; }
EX int h0(Eh *h) { return en(h->e); } EX int h1(Eh *h) { return en((int &)h->e); } EX int h2(Eh *h) { return en((E2 &)h->e); } EX int h3(Ih *h) { return en(h->e); } EX int h4(Ih *h) { return en((unsigned &)h->e); } EX int h5(Ih *h) { return en(h->u); } EX int h6(Ih *h) { return en((const int &)h->e); } EX int h7(Ih *h) { return en((E1 &)h->e); }
struct Ph { int *p; int n; }; NI int pt(int *&p) { return 1; } NI int pt(const int *&p) { return 100; } NI int pt(int *const &p) { return 2000; } NI int pt(float *&p) { return 30000; } EX int i0(Ph *h) { return pt(h->p); } EX int i1(Ph *h) { return pt((const int *&)h->p); } EX int i2(Ph *h) { return pt((int *const &)h->p); } EX int i3(Ph *h) { return pt((float *&)h->p); }
// stores: integer variables that hold a pointer to another class, merged variables, references, typedefs
struct HT { int k; Tag *t; Point *p; const Tag *c; }; NI int uh(HT *h) { sink += h->t->t + (h->p ? (int)h->p->x : 3) + (h->c ? h->c->u : 0); return h->k; } NI Two *mkp(Two *d) { sink++; return d; } NI u64 mki(Two *d) { sink += 2; return (u64)d; }
EX int k0(Two *d) { HT h; h.k = 1; h.t = (Tag *)mki(d); h.p = 0; h.c = 0; return uh(&h); } EX int k1(Two *d, int n) { HT h; h.k = n; u64 v = n > 1 ? (u64)d : mki(d); h.t = (Tag *)v; h.p = (Point *)v; h.c = (Tag *)(v + 4); return uh(&h) + (int)(v == (u64)d); }
EX int k2(Two *d, int n) { HT h; Two *v = n > 1 ? d : mkp(d); h.k = n; h.t = v; h.p = v; h.c = (Tag *)(void *)v; return uh(&h); } EX int k3(Tag *d, Two *e, int n) { HT h; h.k = n; h.t = d; h.c = d; h.p = e; return uh(&h); }
EX int k4(Two &d, Tag &t) { HT h; h.k = 1; h.t = (Tag *)(void *)&d; h.p = (Point *)&t; h.c = &t; return uh(&h); } typedef Tag *TP; typedef Two *WP; EX int k5(WP d, TP t) { HT h; h.k = 1; h.t = t; h.p = 0; h.c = (TP)(void *)d; return uh(&h); }
EX int k6(Two *d, int n) { HT h; h.k = n; h.p = 0; h.c = 0; for (int i = 0; i < (n & 3) + 1; i++) { h.t = (Tag *)(void *)d; sink += uh(&h); d = mkp(d); } return sink; }
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
