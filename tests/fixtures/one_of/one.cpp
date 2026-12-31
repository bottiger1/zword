// Functions of equal code that the linker puts at one address. The name of
// a caller says which of them the source calls.
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif

// Two classes that share nothing.
struct Alpha { int a, b; NOINLINE int sum() const; NOINLINE void clear(); };
struct Beta { int x, y; NOINLINE int total() const; NOINLINE void reset(); };
int Alpha::sum() const { return a * 31 + b; }
int Beta::total() const { return x * 31 + y; }
void Alpha::clear() { a = 7; b = 9; }
void Beta::reset() { x = 7; y = 9; }

struct Holder { int pad; Alpha alpha; Beta beta; };

// A class, one derived from it, one that begins with it, and a function.
struct Inner { int a, b; NOINLINE int inner() const; };
struct Derived : Inner { NOINLINE int derived() const; };
struct Outer { Inner in; int c; NOINLINE int outer() const; };
int Inner::inner() const { return a * 17 - b; }
int Derived::derived() const { return a * 17 - b; }
int Outer::outer() const { return in.a * 17 - in.b; }

struct Plain { int a, b; NOINLINE int plain() const; };
int Plain::plain() const { return a * 13 ^ b; }
NOINLINE int plain_of(const Plain *p) { return p->a * 13 ^ p->b; }

// One template, and one name with two prototypes.
template <class T> struct Box { T *from, *to; NOINLINE long long bytes() const; };
template <class T> long long Box<T>::bytes() const { return (char *)to - (char *)from + 5; }
NOINLINE void put(int *p, int v) { p[3] = v ^ 0x55; }
NOINLINE void put(unsigned *p, unsigned v) { p[3] = v ^ 0x55; }

// Other numbers of parameters.
NOINLINE int none() { return 0x1234; }
NOINLINE int takes(int, int) { return 0x1234; }

EXPORT int use_alpha_sum(Alpha *p) { return p->sum() + 1; }
EXPORT int use_beta_total(Beta *p) { return p->total() + 2; }
EXPORT int use_held_alpha_sum(Holder *h) { return h->alpha.sum() + 3; }
EXPORT int use_held_beta_total(Holder *h) { return h->beta.total() + 4; }
EXPORT void use_alpha_clear(Holder *h) { h->pad = 1; h->alpha.clear(); h->pad = 2; }
EXPORT void use_beta_reset(Holder *h) { h->pad = 1; h->beta.reset(); h->pad = 2; }
EXPORT int use_inner(Inner *p) { return p->inner() + 5; }
EXPORT int use_derived(Derived *p) { return p->derived() + 6; }
EXPORT int use_derived_inner(Derived *p) { return p->inner() + 7; }
EXPORT int use_outer(Outer *p) { return p->outer() + 8; }
EXPORT int use_outer_inner(Outer *p) { return p->in.inner() + 9; }
EXPORT int use_inner_as_derived(Inner *p) { return static_cast<Derived *>(p)->derived() + 10; }
EXPORT int use_plain(Plain *p) { return p->plain() + 11; }
EXPORT int use_plain_of(Plain *p) { return plain_of(p) + 12; }
EXPORT long long use_box_int(Box<int> *p) { return p->bytes() + 13; }
EXPORT long long use_box_float(Box<float> *p) { return p->bytes() + 14; }
EXPORT int use_put_int(int *p) { put(p, 3); return p[1]; }
EXPORT int use_put_unsigned(unsigned *p) { put(p, 3u); return p[1]; }
EXPORT int use_none() { return none() + 15; }
EXPORT int use_takes(int a) { return takes(a, a + 1) + 16; }
EXPORT int use_both(Alpha *p, Beta *q) { return p->sum() * q->total(); }
EXPORT int use_nested(Alpha *p) { return takes(p->sum(), 3) + 17; }
typedef int (*Unary)(const Plain *);
EXPORT Unary give_plain_of() { return plain_of; }
typedef int (*Nullary)();
EXPORT void store_none(Nullary *to) { to[2] = none; }

// A class without members, which stands where the other base of `Both` does.
struct Mix { NOINLINE long long tag() const; };
struct Body { int v; NOINLINE long long mark() const; };
struct Both : Mix, Body {};
long long Mix::tag() const { return (long long)this * 3; }
long long Body::mark() const { return (long long)this * 3; }
EXPORT long long use_mix_as_body(Mix *p) { return static_cast<Both *>(p)->mark() + 18; }
EXPORT long long use_body_as_mix(Body *p) { return static_cast<Both *>(p)->tag() + 19; }

// Callers of equal code, and an object that may be either.
EXPORT int use_alpha_only(Alpha *p) { return p->sum() + 20; }
EXPORT int use_beta_only(Beta *p) { return p->total() + 20; }
struct Either { int kind; union { Alpha alpha; Beta beta; }; };
EXPORT int use_either_alpha(Either *p) { return p->alpha.sum() + 21; }
EXPORT int use_either_beta(Either *p) { return p->beta.total() + 22; }

// An object in the bytes at the start of another.
struct Tenant { int a, b, c; NOINLINE int worth() const; };
struct Room { alignas(4) char bytes[8]; int used; NOINLINE int value() const; };
int Tenant::worth() const { return a * 19 + c; }
int Room::value() const { return *(const int *)bytes * 19 + used; }
EXPORT int use_worth(Room *p) { return reinterpret_cast<Tenant *>(p->bytes)->worth() + 23; }
EXPORT int use_value(Room *p) { return p->value() + 24; }
