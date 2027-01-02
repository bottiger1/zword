/* Functions that cl splits at a saved register (the unwind data chains the
   second row to the first, which runs into it), and members in loops. Built
   with -DEDIT_new for the new build; EX makes other instructions there. */
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define OUT __declspec(noinline)
#else
#define API extern "C" __attribute__((noinline, noclone))
#define OUT __attribute__((noinline, noclone))
#endif
#ifdef EDIT_new
#define NEW(a, b) b
#define EX(x) ((x) * 7 + 3)
#else
#define NEW(a, b) a
#define EX(x) (x)
#endif
typedef long long ll;
struct V { virtual int f0(int); virtual int f1(int); virtual int f2(int); virtual int f3(int); };
#define BODY(f, k) int V::f(int x) { return x + k; }
BODY(f0, 10) BODY(f1, 21) BODY(f2, 32) BODY(f3, 43)
struct N { ll pad[7]; N *next; ll a, b, c; V *v; };
OUT ll ext(ll x) { static volatile ll z; z = x; return z; }
/* No slot and no member changes. */
API void kept(N *p, ll x) { for (; p; p = p->next) ext(p->c + EX(x)); }
/* Slot 0x8 to 0x18, member 0x40 to 0x48. */
API void slot(N *p, int x) { for (; p; p = p->next) p->v->NEW(f1, f3)(EX(x)); }
API void member(N *p, ll x) { for (; p; p = p->next) ext(p->NEW(a, b) + EX(x)); }

/* The new build has the code of `inner` in `outer`. cl puts it into a row
   chained to `outer`, which is no function but is compared with `inner`. Slot
   0x8 to 0x18. */
#ifndef EDIT_new
#define MAYBE static OUT
#elif defined _MSC_VER
#define MAYBE static __forceinline
#else
#define MAYBE static inline __attribute__((always_inline))
#endif
OUT ll ext2(ll x, ll y) { static volatile ll z; z = x * y; return z; }
MAYBE ll inner(N *p, ll x) {
    ll s = ext(p->a + x), t = ext2(p->b, x);
    for (N *q = p; q; q = q->next) { s += ext(q->c) * x; t ^= ext2(q->pad[5], s + x); p->pad[6] += s * t; }
    p->pad[4] = s; p->pad[2] = t;
    p->v->NEW(f1, f3)((int)(s * 99 + t));
    return s + t;
}
API ll outer(N *p, ll x) {
    if (p->v->f0((int)x) || p->v->f2((int)x + 1)) return 0;
    return inner(p, x) ^ 1;
}

struct List { ll *at, *end, *room; void push(ll v); };
OUT void List::push(ll v) { if (end != room) *end++ = v; }
struct P { ll pad[7]; P *next; List names, users; ll q[20]; };
/* names (0x40) to users (0x58) of the object of each round. */
API void linked(P *p, ll x) {
    while (p) { P *next = p->next; p->q[1] = x; p->NEW(names, users).push(EX(x)); p = next; }
}
API void each(P **p, int n, ll x) {
    for (int i = 0; i < n; i++) { P *o = p[i]; o->q[1] = EX(x); o->NEW(names, users).push(x); }
}
/* No member: from one element to the next, whose size changes. */
struct E { ll v, w; NEW(ll, List) tail; };
OUT void take(E *e, ll x) { e->v += x; }
API void steps(E *e, int n, ll x) { for (int i = 0; i < n; i++) take(e + i, EX(x)); }
API void until(E *e, E *end, ll x) { do { e->w = x; take(e, EX(x)); } while (++e != end); }
