// Pointers C++ would give to another function of the callee's name if a text
// left a conversion out. See README.md.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#endif
extern "C" int sink; int sink;
#ifdef _MSC_VER
extern "C" int _fltused; int _fltused;
#endif
struct Ani { int legs; int age; };
struct Dog : Ani { int tail; };
struct Pup : Dog { int toys; };
struct Tag { int id; };
struct Mark : Ani, Tag { int m; };
struct Bag { Dog d; Dog *pd; const Dog *cd; Dog row[4]; Pup pup; int n; };
NI int feed(Ani *a) { sink += a->legs; return 1; }
NI int feed(Dog *d) { sink += d->tail; return 20; }
NI int feed(const Dog *d) { sink += d->age; return 300; }
NI int look(int *p) { sink += *p; return 4; }
NI int look(const int *p) { sink -= *p; return 50; }
NI int hold(Ani *a) { sink += a->age; return 2; }
NI int two(int k, Ani *a, float f) { sink += a->age * k; return (int)f; }
NI int two(int k, Dog *a, float f) { sink += a->tail * k; return 7 * (int)f; }
NI int tagged(Tag *t) { sink += t->id; return 3; }
NI int tagged(Mark *t) { sink += t->m; return 60; }
struct Pen { int n; NI int add(Ani *a) { n += a->legs; return n; } NI int add(Dog *a) { n -= a->tail; return n; } NI int at(int i) const { return n + i; } NI int at(int i) { return n++ - i; } };
struct Run : Pen { int k; };
EX int a0(Dog *d) { return feed((Ani *)d) + 1; }
EX int a1(Dog *d) { return feed(d) + 1; }
EX int a2(Dog *d) { return feed((const Dog *)d) + 1; }
EX int a3(Pup *d) { return feed((Dog *)d) + 1; }
EX int a4(Pup *d) { return feed((Ani *)d) + 1; }
EX int a5(int *p) { return look((const int *)p) + 1; }
EX int a6(int *p) { return look(p) + 1; }
EX int a7(Dog *d) { return hold(d) + 1; }
EX int a8(Dog *d, int k) { return two(k + 1, (Ani *)d, 2.0f) + 1; }
EX int a9(Bag *b) { return feed((Ani *)&b->d) + feed((Ani *)b->pd) * 3; }
EX int b1(Bag *b) { return feed((Ani *)b->cd) + feed(b->cd) * 3; }
EX int b2(Dog *d, Dog *e, int k) { return feed((Ani *)(k ? d : e)) + 1; }
EX int b3(Dog *d, int k) { return feed((Ani *)(d + k)) + 1; }
EX int b4(Mark *m) { return tagged((Tag *)(void *)m) + 1; }
EX int b6(int k) { Dog d; d.legs = k; d.age = k + 1; d.tail = k * 3; return feed((Ani *)&d) + feed(&d) + d.tail; }
EX int b8(Pen *p, Dog *d) { return p->add((Ani *)d) + p->add(d) * 3; }
EX int c3(Dog *d, int k) { if (feed((Ani *)d) > k && feed((const Dog *)d) > k) return 1; return 2; }
EX int d0(int k) { Dog d; d.legs = k; d.age = k + 1; d.tail = k * 3; return feed((Ani *)&d) + d.tail; }
EX int d1(int k) { int v[4] = {k, k + 1, k * 2, k ^ 5}; return look((const int *)v) + v[k & 3]; }
EX int d2(int k) { Mark m; m.legs = k; m.age = k + 1; m.id = k * 3; m.m = 7; return tagged((Tag *)(void *)&m) + m.id; }
Dog gd = {4, 5, 6}; Pup *gp; int gi[4] = {1, 2, 3, 4};
EX int d4() { return feed((Ani *)&gd) + 1; }
EX int d5() { return feed((const Dog *)&gd) + look((const int *)gi) * 3; }
EX int d6(Pup *p) { gp = p; int s = feed((Dog *)gp); return s + feed((Ani *)gp); }
EX int d7(Dog *d) { return feed((Ani *)d) == 1 ? hold(d) : 9; }
// Another number of arguments, another class altogether, `void *`.
NI int wide(void *p, int n) { sink += *(int *)p; return n; }
NI int wide(Ani *a) { sink += a->legs; return 1; }
NI int wide(Tag *a) { sink += a->id; return 2; }
NI int any(void *p) { sink += *(int *)p; return 3; }
NI int any(Dog *d) { sink += d->tail; return 4; }
NI int any(Tag *d) { sink -= d->id; return 5; }
EX int e0(Dog *d) { return wide(d, 3) + 1; }
EX int e1(Dog *d) { return wide(d) + 1; }
EX int e2(Dog *d) { return any((void *)d) + 1; }
EX int e3(Ani *d) { return any(d) + 1; }
EX int e4(Pup *d) { return any(d) + 1; }
EX int e5(Mark *m) { return wide((Ani *)m) + 1; }
EX int b9(Run *p, int i) { return ((const Run *)p)->at(i) + 1; }
EX int c0(Run *p, int i) { return p->at(i) + 1; }
