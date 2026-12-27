// Calls through the PLT to functions whose names have letters outside ASCII
// or template arguments. See README.md.
#define NI __attribute__((noipa))
struct Tag { int id; };
struct Dog { int legs, tail; };
struct Crème { int n; int pâte(int k); };
NI int cach(Dog *d) { return d->tail - 1; }
NI int caché(Tag *t) { return t->id * 7 + 1; }
NI int été(int naïf) { return naïf * naïf + 3; }
NI int Crème::pâte(int k) { return n * k; }
template <class T> NI int read_as(T *p, float by) { return *(int *)p * (int)by; }
template <class T> NI int first(T *p) { return *(int *)p; }
extern "C" int e0(Tag *t) { return caché(t) + 1; }
extern "C" int e1(int k) { return été(k + 2) + 1; }
extern "C" int e2(Crème *c) { return c->pâte(3) + 1; }
extern "C" int e3(Dog *d) { return cach(d) + 1; }
extern "C" int e4(Tag *t, float by) { return read_as<Tag>(t, by) + 1; }
extern "C" int e5(Dog *d) { return first<const Dog *>((const Dog **)d) + 1; }
