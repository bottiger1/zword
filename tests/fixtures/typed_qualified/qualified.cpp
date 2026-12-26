// `const`, `volatile` and `mutable` places given to references, where an
// overload takes the other kind. See README.md.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#endif
struct Point { float x, y, z; }; struct Held { Point value; int n; }; struct Spot { int k; Held at; }; typedef const Point CPT; typedef Held HT;
extern "C" int sink; int sink;
NI int cn(const Point &p) { sink++; return (int)p.x + 1; } NI int cn(Point &p) { p.x += 1; return (int)p.x + 100; }
// const members of objects that are not const
struct CM { const Point c; int n; }; struct CW { int k; CM m; CM a[2]; const CM cm; }; struct CH { const Held h; Point p; };
EX int a0(CM *s) { return cn(s->c) + 1; } EX int a1(CM *s) { return cn((Point &)s->c) + 1; } EX int a2(CW *s) { return cn(s->m.c) + 1; } EX int a3(CW *s) { return cn((Point &)s->m.c) + 1; }
EX int a4(CW *s, int i) { return cn(s->a[i & 1].c) + 1; } EX int a5(CW *s, int i) { return cn((Point &)s->a[i & 1].c) + 1; }
EX int a6(CH *s) { return cn(s->h.value) + 1; } EX int a7(CH *s) { return cn((Point &)s->h.value) + 1; } EX int a8(CW *s) { return cn(s->cm.c) + 1; }
// const methods, mutable members
struct Mut { mutable Held h; Point q; int n; NI int cg() const { return cn(h.value) + n; } NI int cc() const { return cn((const Point &)h.value) + n; } NI int g() { return cn(h.value) + n; } NI int gc() { return cn((const Point &)h.value) + n; } NI int cq() const { return cn(q) + n; } NI int qq() { return cn(q) + n; } };
struct Plain { Held h; int n; NI int cg() const { return cn(h.value) + n; } NI int cc() const { return cn((Point &)h.value) + n; } NI int g() { return cn(h.value) + n; } NI int gc() { return cn((const Point &)h.value) + n; } };
EX int b0(Mut *m) { return m->cg() + 1; } EX int b1(Mut *m) { return m->cc() + 1; } EX int b2(Mut *m) { return m->g() + 1; } EX int b3(Mut *m) { return m->gc() + 1; } EX int b4(Mut *m) { return m->cq() + m->qq(); }
EX int b5(Plain *m) { return m->cg() + 1; } EX int b6(Plain *m) { return m->cc() + 1; } EX int b7(Plain *m) { return m->g() + 1; } EX int b8(Plain *m) { return m->gc() + 1; }
EX int m0(const Mut *m) { return cn(m->h.value) + 1; } EX int m1(const Mut *m) { return cn((const Point &)m->h.value) + 1; } EX int m2(const Plain *m) { return cn(m->h.value) + 1; } EX int m3(const Plain *m) { return cn((Point &)m->h.value) + 1; }
// arrays
struct Arr { Point v[4]; int n; }; struct Arh { int k; Held h[3]; }; struct CAr { const Point v[4]; int n; };
EX int c0(Arr *a) { return cn(a->v[0]) + 1; } EX int c1(Arr *a) { return cn((const Point &)a->v[0]) + 1; } EX int c2(Arr *a, int i) { return cn((const Point &)a->v[i & 3]) + 1; } EX int c3(Arh *a) { return cn((const Point &)a->h[1].value) + 1; } EX int c4(Arh *a, int i) { return cn(a->h[i & 1].value) + 1; }
EX int c5(Arh *a, int i) { return cn((const Point &)a->h[i & 1].value) + 1; } EX int c6(CAr *a) { return cn(a->v[0]) + 1; } EX int c7(CAr *a) { return cn((Point &)a->v[0]) + 1; } EX int c8(Held *h, int i) { return cn((const Point &)h[i & 3].value) + 1; } EX int c9(const Held *h, int i) { return cn(h[i & 3].value) + 1; }
// volatile
NI int vo(const volatile Point &p) { sink++; return (int)p.x + 1; } NI int vo(volatile Point &p) { p.x += 2; return (int)p.x + 100; } NI int vw(const Point &p) { sink++; return (int)p.x + 5; } NI int vw(volatile Point &p) { p.x += 3; return (int)p.x + 50; } NI int vw(Point &p) { p.x += 4; return (int)p.x + 500; }
EX int d0(Held *h) { return vo((const volatile Point &)h->value) + 1; } EX int d1(Held *h) { return vo(h->value) + 1; } EX int d2(Held *h) { return vw((volatile Point &)h->value) + 1; } EX int d3(Held *h) { return vw((const Point &)h->value) + 1; } EX int d4(Held *h) { return vw(h->value) + 1; } EX int d5(Point *h) { return vw((volatile Point &)*h) + 1; } EX int d6(Spot *h) { return vw((volatile Point &)h->at.value) + 1; }
// templates
template <class T> struct Bx { T v; int n; }; template <class T> NI int tf(const T &t) { sink++; return (int)t.x + 1; } template <class T> NI int tf(T &t) { t.x += 1; return (int)t.x + 100; } template <class T> NI int bx(const Bx<T> &b) { sink++; return b.n; } template <class T> NI int bx(Bx<T> &b) { b.n++; return b.n * 3; }
struct Hb { Bx<Point> b; int k; }; EX int e0(Bx<Point> *b) { return tf<Point>((const Point &)b->v) + 1; } EX int e1(Bx<Point> *b) { return tf<Point>(b->v) + 1; } EX int e2(Hb *b) { return bx((const Bx<Point> &)b->b) + 1; } EX int e3(Hb *b) { return bx(b->b) + 1; } EX int e4(Hb *b) { return tf<Point>((const Point &)b->b.v) + 1; }
// results
NI Held &pr(Held &a) { sink++; return a; } NI const Held &pc(const Held &a) { sink++; return a; } NI Point &qr(Point &a) { sink++; return a; } NI const Point &qc(const Point &a) { sink++; return a; } NI Held *pp(Held *a) { sink++; return a; } NI const Held *ppc(const Held *a) { sink++; return a; }
EX int f0(Held *h) { return cn(pr(*h).value) + 1; } EX int f1(Held *h) { return cn((const Point &)pr(*h).value) + 1; } EX int f2(Held *h) { return cn(pc(*h).value) + 1; } EX int f3(Held *h) { return cn((Point &)pc(*h).value) + 1; }
EX int f4(Point *h) { return cn(qr(*h)) + 1; } EX int f5(Point *h) { return cn((const Point &)qr(*h)) + 1; } EX int f6(Point *h) { return cn(qc(*h)) + 1; } EX int f7(Point *h) { return cn((Point &)qc(*h)) + 1; }
EX int f8(Held *h) { return cn((const Point &)pp(h)->value) + 1; } EX int f9(Held *h) { return cn(pp(h)->value) + 1; } EX int g0(Held *h) { return cn(ppc(h)->value) + 1; } EX int g1(Held *h) { return cn((Point &)ppc(h)->value) + 1; }
// reference parameters, typedefs, pointers through pointers
EX int h0(const Held &h) { return cn(h.value) + 1; } EX int h1(Held &h) { return cn((const Point &)h.value) + 1; } EX int h2(Held &h) { return cn(h.value) + 1; } struct TD { CPT c; int n; }; EX int h3(TD *t) { return cn(t->c) + 1; } EX int h4(TD *t) { return cn((Point &)t->c) + 1; } EX int h5(HT *t) { return cn((const Point &)t->value) + 1; }
struct Lk { int z; Held *p; const Held *c; Held *const k; }; EX int h6(Lk *l) { return cn(l->p->value) + cn(l->c->value); } EX int h7(Lk *l) { return cn((const Point &)l->p->value) + 1; } EX int h8(Lk *l) { return cn(l->k->value) + 1; } EX int h9(const Lk *l) { return cn(l->p->value) + 1; } EX int i0(const Lk *l) { return cn((const Point &)l->k->value) + 1; }
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
