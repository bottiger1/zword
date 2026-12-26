// Arguments C++ would take as another object or give to another function
// if a text left a conversion out. See README.md.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#define AI __forceinline
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#define AI __attribute__((always_inline)) inline
#endif
struct Point { float x, y, z; }; struct Held { Point value; int n; }; struct Mark : Point { int id; }; struct Spot { int k; Held at; Mark mk; Held more[3]; };
extern "C" int sink; int sink;
NI int take(const Point &p) { sink += (int)p.x; return (int)(p.x * p.y + p.z); }
NI int held(const Held &h) { return h.n; } NI int markf(const Mark &h) { return h.id; }
// J1: references as members, elements, results, parameters
struct RM { int k; Held &r; Mark &m; const Point &p; Spot &s; };
EX int a0(RM *q) { return take(q->r.value) + 1; }
EX int a1(RM *q) { return held(q->r) + 1; }
EX int a2(RM *q) { return take(q->m) + markf(q->m) * 2; }
EX int a3(RM &q) { return take(q.r.value) + take(q.p) * 2 + take(q.m) * 3; }
EX int a4(RM *q) { return take(q->s.at.value) + held(q->s.at) * 2 + take(q->s.mk) * 3; }
EX int a5(const Spot &s) { return take(s.at.value) + held(s.at) * 2 + take(s.mk) * 3 + markf(s.mk) * 5; }
EX int a6(Spot &s) { return take(s.more[0].value) + held(s.more[1]) + take(s.more[2].value); }
EX int a7(Held (&h)[3]) { return held(h[0]) + take(h[0].value) + take(h[1].value); }
struct RR { RM in; int z; }; EX int a8(RR *q) { return take(q->in.r.value) + 1; } EX int a9(RR &q, int i) { return take((&q)[i].in.r.value) + 1; }
NI RM &rrm(RM &a, int w) { sink += w; return a; } NI Held &rh(RM &a) { sink++; return a.r; }
EX int a10(RM &q) { return take(rrm(q, 3).r.value) + take(rh(q).value); }
EX int a11(Held *const &h) { return take(h->value) + 1; } EX int a12(Held *&h) { h++; return take(h->value) + held(*h); }
EX int a13(Held &&h) { return take(h.value) + 1; } EX const Point &a14(RM &q) { sink++; return q.r.value; } EX const Point &a15(Mark &q) { sink++; return q; }
EX const Point &a16(RM *q) { sink++; return q->m; }
EX int a17(Held &h, int c) { Held *p = &h; if (c) p = p + 1; return take(p->value) + held(*p); }
EX int a18(int n, Held &h) { auto f = [&h, &n](int k) { return take(h.value) + k + n; }; return f(1) + f(n); }
// J2
struct Base { Point pos; int id; }; struct Der : Base { Point pos; int more; }; struct Der2 : Der { int q; }; struct Un : Base { int o; }; struct Un2 : Un { int o2; };
EX int b0(const Der *d) { return take(d->Base::pos) + 1; } EX int b1(const Der *d) { return take(d->pos) + 1; } EX int b2(const Der2 *d) { return take(d->Base::pos) + 1; }
EX int b3(const Un2 *d) { return take(d->pos) + 1; } EX int b4(const Der2 &d) { return take(d.Base::pos) + 1; }
struct OT { int pre; Un2 u; Der d; }; EX int b5(const OT &d) { return take(d.u.pos) + take(d.d.Base::pos) * 2 + take(d.d.pos) * 3; }
struct BL { Point at; }; struct BR { Point at; int q; }; struct Two : BL, BR { int t; }; struct Two2 : BL, Un { int t; };
EX int b6(const Two *t) { return take(t->BL::at) + 1; } EX int b7(const Two *t) { return take(t->BR::at) + 1; } EX int b8(const Two2 *t) { return take(t->at) + take(t->pos); }
struct Hm : Base { int z; NI int pos() const { return z; } }; struct Hs : Base { static int pos; int z; }; int Hs::pos = 3; struct Ht : Base { typedef int pos; pos z; }; struct He : Base { enum { pos = 4 }; int z; }; struct Hn : Base { struct pos { int a; }; pos z; };
struct Hb : Base { unsigned pos : 4; }; struct Ha : Base { union { int pos; float fp; }; };
EX int c0(const Hm *d) { return take(d->Base::pos) + d->pos(); } EX int c1(const Hs *d) { return take(d->Base::pos) + d->z + Hs::pos; } EX int c2(const Ht *d) { return take(d->Base::pos) + d->z; }
EX int c3(const He *d) { return take(d->Base::pos) + d->z + He::pos; } EX int c4(const Hn *d) { return take(d->Base::pos) + d->z.a; } EX int c5(const Hb *d) { return take(d->Base::pos) + d->pos; } EX int c6(const Ha *d) { return take(d->Base::pos) + d->pos; }
template <class B> struct Tm : B { int pos; int t; }; template <class B> struct Tn : B { int t; };
EX int c7(const Tm<Base> *d) { return take(d->Base::pos) + d->pos; } EX int c8(const Tn<Base> *d) { return take(d->pos) + d->t; }
struct Vb { Point vp; int v; }; struct Vd : virtual Vb { Point vp; int e; }; struct Vm : Vd, Base { int f; };
EX int c9(Vm *d) { return take(d->Vb::vp) + take(d->Vd::vp) * 2 + take(d->pos); }
struct VN : virtual Vb, Base { int g; }; EX int c10(VN *d) { return take(d->pos) + take(d->vp); }
// J3
struct Ani { int legs, w; }; struct Dog : Ani { int bark; };
NI int feed(const Ani &a) { return a.legs * 3 + sink; } NI int feed(const Dog &d) { return d.bark * 7 - sink; }
EX int d0(Dog *d) { return feed((const Ani &)*d) + 1; } EX int d1(Dog *d) { return feed(*d) + 1; } EX int d2(Dog &d) { return feed((const Ani &)d) + 1; }
// one is a template instance, "show<Dog>" in the debug information
NI int show(const Ani &a) { return a.legs + 5; } template <class T> NI int show(const T &t) { return t.bark + 50; }
EX int d3(Dog *d) { return show((const Ani &)*d) + 1; } EX int d4(Dog *d) { return show(*d) + 1; }
// the other one is always inlined
NI int inl(const Ani &a) { return a.legs + 7; } AI int inl(const Dog &d) { return d.bark * 11 + sink; }
EX int d5(Dog *d) { return inl((const Ani &)*d) + 1; } EX int d6(Dog *d) { return inl(*d) + 1; }
// the other one is only declared in the class
struct Sv { int n; NI int put(const Ani &a) { return a.legs + n; } int put(const Dog &d); NI int one(const Ani &a) { return a.w + n; } NI int two(const Ani &a) { return a.w + n; } AI int two(const Dog &a) { return a.bark - n; } NI int thr(const Ani &a) { return a.w - n; } NI int thr(const Dog &a) { return a.bark - n; } };
EX int d7(Sv *s, Dog *d) { return s->put((const Ani &)*d) + 1; } EX int d8(Sv *s, Dog *d) { return s->one(*d) + 1; } EX int d9(Sv *s, Dog *d) { return s->two((const Ani &)*d) + s->two(*d); } EX int d10(Sv *s, Dog *d) { return s->thr((const Ani &)*d) + 1; }
// constructors, operators, namespaces, overloads in a base
struct Cr { int v; NI Cr(const Ani &a) : v(a.legs) {} NI Cr(const Dog &a) : v(a.bark + 1) {} }; struct Ci { int v; NI Ci(const Ani &a) : v(a.legs) {} AI Ci(const Dog &a) : v(a.bark + 1) {} };
NI int uc(const Cr &c) { return c.v; } NI int ui(const Ci &c) { return c.v; }
EX int e0(Dog *d) { Cr c((const Ani &)*d); return uc(c) + 1; } EX int e1(Dog *d) { Ci c((const Ani &)*d); return ui(c) + 1; }
NI bool operator==(const Ani &a, const Ani &b) { return a.legs == b.legs; } NI bool operator==(const Dog &a, const Dog &b) { return a.bark == b.bark; } NI int operator+(const Ani &a, int k) { return a.legs + k; }
EX int e2(Dog *a, Dog *b) { return (const Ani &)*a == (const Ani &)*b; } EX int e3(Dog *a) { return *a + 3; }
namespace na { NI int eat(const Ani &a) { return a.legs + 1; } } namespace nb { NI int eat(const Dog &a) { return a.bark + 1; } }
EX int e4(Dog *a) { return na::eat(*a) + nb::eat(*a) * 2; }
struct Bs { int m; NI int go(const Ani &a) { return a.legs + m; } }; struct Bd : Bs { NI int go(const Dog &a) { return a.bark + m; } };
EX int e5(Bd *b, Dog *a) { return b->Bs::go(*a) + b->go(*a); }
#ifdef _MSC_VER
int Sv::put(const Dog &d) { return d.bark; }
extern "C" int _fltused = 0;
#endif
