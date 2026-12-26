// Pointers to a class read as pointers to one of its bases, with and without
// the offset of the base. See README.md.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#endif
struct Obj { int refs; int v; };
struct Tag { int tag; int more; };
struct Two : Obj, Tag { int q; };
struct Big { int size; Two two; };
struct Low { int low; };
struct Three : Low, Two { int last; };
struct Far : virtual Tag { int far_off; };
struct Holder { int k; Tag *t; Obj *o; };
extern "C" int sink; int sink;
Tag *last_tag;
template <class To, class From> To *as(From *from) { return reinterpret_cast<To *>(from); }

NI int use_tag(const Tag *t) { sink += t->tag; return t->more; }
NI int use_obj(Obj *o) { sink += o->refs; return o->v; }
NI int use_two(Two *t) { sink += t->q; return t->v; }
NI int ref_tag(const Tag &t) { sink += t.tag; return t.more; }
NI Two *find(Two *d) { sink++; return d; }

// The same address as another class.
EX int given(Two *d) { return use_tag(as<Tag>(d)) + 1; }
EX int given_ref(Two *d) { return ref_tag(*as<Tag>(d)) + 1; }
EX int given_found(Two *d) { return use_tag(as<Tag>(find(d))) + 1; }
EX int given_member(Big *b) { return use_tag(as<Tag>(&b->two)) + 1; }
EX int given_third(Three *d) { return use_tag(as<Tag>(d)) + 1; }
EX int given_inner(Three *d) { return use_two(as<Two>(d)) + 1; }
EX int given_one(Two *d, Tag *t, int n) { return use_tag(n > 3 ? t : as<Tag>(d)) + 1; }
EX int given_far(Far *f) { return use_tag(as<Tag>(f)) + 1; }
EX int down(Tag *t) { return use_two(as<Two>(t)) + 1; }
EX Tag *returned(Two *d) { sink++; return as<Tag>(d); }
EX int stored(Holder *h, Two *d) { h->t = as<Tag>(d); return sink; }
EX int kept(Two *d) { last_tag = as<Tag>(d); return sink; }
EX int compared(Two *d, Tag *t) { return as<Tag>(d) == t ? sink : 7; }

// The address of the base, and one that is the same.
// Neither is a base of the other.
struct Other { int a, b; };
NI int use_other(Other *o) { sink += o->a; return o->b; }
EX int unrelated(Two *d) { return use_other(as<Other>(d)) + 1; }

EX int stepped(Two *d) { return use_tag(d) + 1; }
EX int first(Two *d) { return use_obj(d) + 1; }
EX int first_kept(Holder *h, Two *d) { h->o = d; return sink; }
EX int first_same(Two *d, Obj *o) { return d == o ? sink : 7; }

// Where a place could be missed: overloads, objects of references, parentheses and quotes in
// strings, more arguments than registers, templates, chains of stores, loops.
struct Hold { Tag *t; Two *w; Tag *ta[2]; Two *volatile vw; };
NI int over(Tag *t) { sink += t->tag; return 1; }
NI int over(const Tag *t) { sink += t->tag; return 100; }
NI int over(Two *t) { sink += t->q; return 10000; }
NI int over_ref(Tag &t) { sink += t.tag; return 1; }
NI int over_ref(const Tag &t) { sink += t.tag; return 100; }
NI Two &same(Two &d) { sink++; return d; }
NI int said(const char *s, Tag *t, const char *z) { sink += t->tag; return s[1] + z[0]; }
NI int nine(int a, double x, Tag *t, float y, Obj *o, int b, const Tag *u, Two *w, Tag *z, int c, Tag *zz) { sink += a + (int)x + t->tag + (int)y + o->v + b + u->more + w->q + z->tag + c + zz->more; return t->more; }
template <class T> NI int read_as(T *t, int n) { sink += n; return *(int *)t; }
EX int over_tag(Two *d) { return over(as<Tag>(d)) + 1; }
EX int over_const(Two *d) { return over(as<const Tag>(d)) + 1; }
EX int over_down(Tag *d) { return over(as<Two>(d)) + 1; }
EX int over_object(Two &d) { return over(as<Tag>(&d)) + 1; }
EX int ref_object(Two &d) { return over_ref(*as<const Tag>(&d)) + 1; }
EX int ref_found(Two *d) { return over_ref(*as<Tag>(&same(*d))) + 1; }
EX Tag &returned_object(Two &d) { sink++; return *as<Tag>(&d); }
EX Two *returned_down(Tag *t) { sink++; return as<Two>(t); }
EX int in_strings(Two *d) { return said("d = d, (d)", as<Tag>(d), "\" ? (struct Tag *)d : d") + 1; }
EX int many(Two *d, double x, float y, Tag *t) { return nine(1, x, as<Tag>(d), y, d, 5, as<Tag>(d), d, as<Tag>(d), 9, t) + 1; }
EX int template_of(Two *d) { return read_as<Tag>(as<Tag>(d), 3) + 1; }
EX int chain(Hold *h, Two *d) { h->t = h->ta[0] = h->ta[1] = as<Tag>(d); return sink; }
EX int element(Hold *h, Two *d, int n) { h->ta[n & 1] = as<Tag>(d); return sink; }
EX int again(Hold *h, Two *d, int n) { int s = 0; for (int i = 0; i < (n & 3); i++) { s += over(as<Tag>(d)); d = find(d); } return s; }
EX int either(Two *d, Two *o, int n) { Tag *t = n > 1 ? as<Tag>(o) : as<Tag>(d); int s = use_tag(t); return s * n + use_tag(t); }
EX int read_twice(Hold *h) { int s = over(as<Tag>(h->vw)); return s + over(as<Tag>(h->w)); }

// Names with letters outside ASCII, which the text writes as `\u{e9}`: of callees, variables,
// members and classes; called without a PLT. `Hy` has members of the names of its base, of other types.
#ifdef _MSC_VER
#define IN NI
#else
#define IN NI __attribute__((visibility("hidden")))
#endif
struct Hd { Tag *t; Two *w; };
struct Hy : Obj, Hd { Two *t; Tag *w; };
struct Caf\u00e9 { Tag *cl\u00e9; Two *two; };
struct Cr\u00e8me : Obj, Tag { int q; };
IN Hd *cach\u00e9(Hy *h) { sink++; return h; }
IN Two *id\u00e9(Two *d) { sink++; return d; }
IN int use_creme(Cr\u00e8me *c) { sink += c->q; return c->v; }
EX int letter_first(Hy *h, Tag *t) { cach\u00e9(h)->t = t; return sink; }
EX int letter_second(Hy *h, Two *d) { cach\u00e9(h)->w = d; return sink; }
EX int letter_moved(Hy *h, Two *d) { cach\u00e9(h)->t = as<Tag>(d); return sink; }
EX int letter_given(Two *d) { return use_tag(as<Tag>(id\u00e9(d))) + 1; }
EX int letter_back(Tag *t) { return use_tag(as<Tag>(id\u00e9(as<Two>(t)))) + 1; }
EX int letter_names(Caf\u00e9 *c, Two *na\u00eff) { c->cl\u00e9 = as<Tag>(na\u00eff); return sink; }
EX int letter_member(Caf\u00e9 *c) { return use_two(as<Two>(c->cl\u00e9)) + 1; }
EX int letter_class(Tag *t) { return use_creme(as<Cr\u00e8me>(t)) + 1; }

// A base that begins the class, which has a table of virtual functions.
struct Shown { virtual int show(); int s; };
int Shown::show() { return s; }
struct Wide : Shown { int show() override; int w; };
int Wide::show() { return w; }
IN int use_wide(Wide *w) { sink += w->w; return w->s; }
EX int wide_given(Shown *v) { return use_wide(static_cast<Wide *>(v)) + 1; }

#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
