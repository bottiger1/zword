// Objects given to a `const T &` that are not `const`, objects returned as
// their base. See README.md.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#endif
struct Point { float x, y, z; }; struct Held { Point value; int n; }; struct Mark : Point { int id; }; struct Spot { int k; Held at; Mark mk; }; typedef Point PT; typedef const Point CPT;
extern "C" int sink; int sink;
// const against non-const
NI int cn(const Point &p) { return (int)p.x + 1; } NI int cn(Point &p) { p.x += 1; return (int)p.x + 100; }
EX int a0(Spot *s) { return cn((const Point &)s->at.value) + 1; } EX int a1(Spot *s) { return cn(s->at.value) + 1; }
EX int a2(Point *p) { return cn((const Point &)*p) + 1; } EX int a3(Point *p) { return cn(*p) + 1; }
EX int a4(Held *h) { return cn((const Point &)h->value) + 1; } EX int a5(Held &h) { return cn((const Point &)h.value) + 1; } EX int a6(const Held *h) { return cn(h->value) + 1; }
struct Pair { int k; Point a, b; }; EX int a7(Pair *s) { return cn((const Point &)s->b) + 1; } EX int a8(Pair *s) { return cn(s->b) + 1; }
NI Held &ph(Held &a) { sink++; return a; } EX int a9(Held *h) { return cn((const Point &)ph(*h).value) + 1; }
// const T & against T &&
NI int rv(const Point &p) { return (int)p.x + 1; } NI int rv(Point &&p) { return (int)p.x + 200; }
EX int b0(Spot *s) { return rv(s->at.value) + 1; } EX int b1(Spot *s) { return rv((Point &&)s->at.value) + 1; } EX int b2(Point *p) { return rv((Point &&)*p) + 1; } EX int b3(Pair *p) { return rv((Point &&)p->b) + 1; }
NI Point mk(int k) { Point p = {(float)k, 2, 3}; return p; } EX int b4(int k) { return rv(mk(k)) + 1; } NI int t1(const Point &p) { return (int)p.y; } EX int b5(int k) { return t1(mk(k)) + 1; }
// one name, two types; typedefs; incomplete
namespace n1 { struct Same { int a, b, c; }; NI int g(const Same &s) { return s.a; } } namespace n2 { struct Same { float a, b, c; }; struct W { Same s; int z; }; NI int g(const Same &s) { return (int)s.a; } }
EX int c0(n2::W *w) { return n1::g((const n1::Same &)w->s) + 1; } EX int c1(n2::W *w) { return n2::g(w->s) + 1; }
NI int td(const PT &p) { return (int)p.z; } NI int tc(CPT &p) { return (int)p.y; } EX int c2(Spot *s) { return td(s->at.value) + tc(s->at.value); }
struct Inc; struct HasInc { Inc *i; int n; }; NI int ti(const Inc &i) { return *(const int *)&i; } EX int c3(HasInc *h) { return ti(*h->i) + 1; } EX int c4(Spot *s) { return ti((const Inc &)s->at) + 1; }
NI int loc1(int *q) { struct L { int a, b, c; }; struct F { NI static int f(const L &l) { return l.a + 1; } }; return F::f(*(L *)q); }
NI int loc2(int *q) { struct M { float a, b, c; }; struct F { NI static int f(const M &l) { return (int)l.a + 2; } }; return F::f(*(M *)q); }
EX int c5(int *q) { return loc1(q) + loc2(q); }
// derived class, bare return
struct Multi : Held, Mark { int q; };
EX Point &d0(Mark *m) { sink++; return *m; } EX const Point &d1(const Mark &m) { sink++; return m; } EX Point &d2(Multi *m) { sink++; return (Mark &)*m; } EX Held &d3(Multi *m) { sink++; return *m; } EX Point &&d4(Mark *m) { sink++; return (Point &&)*m; } EX Point &&d5(Point *m) { sink++; return (Point &&)*m; }
struct Cv { float x; }; struct Dv : Point { Point o; operator Point &() { return o; } }; EX Point &d6(Dv *d) { sink++; return *d; } EX Point &d7(Dv *d) { sink++; return d->operator Point &(); }
struct L1 : Point { int a; }; struct R1 : Point { int b; }; struct LR : L1, R1 { int c; }; EX Point &d8(LR *p) { sink++; return (L1 &)*p; }
NI Mark &pm(Mark &m) { sink++; return m; } EX Point &d9(Mark *m) { return pm(*m); }
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
