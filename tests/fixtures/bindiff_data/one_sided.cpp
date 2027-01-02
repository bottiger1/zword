/* Which slots and member offsets one function of a pair uses and the other
   does not. Built with -DEDIT_new for the new build: a virtual function and a
   member are added to S, which moves the slots behind v0 and the members
   behind b, and four functions are changed. */
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define OUT __declspec(noinline)
#define IN __forceinline
#else
#define API extern "C" __attribute__((noinline, noclone))
#define OUT __attribute__((noinline, noclone))
#define IN inline __attribute__((always_inline))
#endif
#ifdef EDIT_new
#define NEW(a, b) b
#define HELPER static IN
#else
#define NEW(a, b) a
#define HELPER static OUT
#endif
inline void *operator new(decltype(sizeof 0), void *p) noexcept { return p; }
struct S {
    virtual int v0(int);
#ifdef EDIT_new
    virtual int added(int);
#endif
    virtual int v1(int);
    virtual int v2(int);
    virtual int v3(int);
    virtual int v4(int);
    long long a, b;
#ifdef EDIT_new
    long long more;
#endif
    long long c, d, e, f;
    S();
};
S::S() : a(1), b(2), c(3), d(4), e(5), f(6) {}
int S::v0(int x) { return x + 1; }
#ifdef EDIT_new
int S::added(int x) { return x * 77; }
#endif
int S::v1(int x) { return x * 3; }
int S::v2(int x) { return x - 9; }
int S::v3(int x) { return x ^ 5; }
int S::v4(int x) { return x / 7; }
API S *make(S *s) { return s ? new (s) S : 0; }

/* Changed by the move alone. v4 is called in one pair, f read in one. */
API int call_1a(S *s) { return s->v1(1) + 1; }
API int call_1b(S *s) { return s->v1(2) + 2; }
API int call_1c(S *s) { return s->v1(3) + 3; }
API int call_4(S *s) { return s->v4(4) + 4; }
API long long read_c1(S *s) { return s->c * 3; }
API long long read_c2(S *s) { return s->c * 5; }
API long long read_c3(S *s) { return s->c * 9; }
API long long read_f(S *s) { return s->f * 3; }
/* The same with other registers and another order. */
#ifdef EDIT_new
API long long registers(int unused, S *s, long long *to) {
    to[1] = s->a;
    to[0] = s->c;
    return unused;
}
#else
API long long registers(S *s, long long *to) {
    to[0] = s->c;
    to[1] = s->a;
    return 0;
}
#endif

/* The function in the slot is loaded before its argument is made, and kept in
   a register in the old build and in the frame in the new one: the same slot
   but for the move. */
#ifndef _MSC_VER
API int argument(int x) { return x * 21; }
API int kept(S *s) {
#ifdef EDIT_new
#define FULL asm volatile("" ::: "rbx", "rbp", "r12", "r13", "r14", "r15")
#else
#define FULL (void)0
#endif
    return s->v4(({ int x = argument(8); FULL; x; })) + 80;
}
#endif

/* Real changes: v1 to v3; v0, which did not move, to the new function one
   slot on, as far as the others moved; and c to e. */
API int other_slot(S *s) { return s->NEW(v1, v3)(5) + 50; }
API int new_slot(S *s) { return s->NEW(v0, added)(6) + 60; }
API long long other_member(S *s) { return s->NEW(c, e) * 11; }

/* One function is inlined in the new build. */
struct T { char pad[0x120]; int p, q, r; };
HELPER int helper(T *t) { return t->p * 7 + t->q * t->q + t->r * 13; }
API int inlines(T *t, int x) { return helper(t) * x; }
