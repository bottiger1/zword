/* `note` and `pair` have old-style definitions, for which MSVC writes the
 * type `void (void)` into the PDB, as for a routine in assembly. Both return
 * nothing and leave RAX alone, and the callers keep `p` there over the call.
 * `typed` is the same with a prototype. */
#define NOINLINE __declspec(noinline)
#define EXPORT __declspec(dllexport)

struct pool {
    int index;
    int count;
};

volatile int total;
volatile int other;

NOINLINE static void note();
NOINLINE static void pair();
NOINLINE static void typed(int n);

/* With DEEP each calls a chain of functions first, as in kept.c. */
#ifdef DEEP
NOINLINE static void inner3(int n) { total = n; }
NOINLINE static void inner2(int n) { inner3(n); total = 2; }
NOINLINE static void inner1(int n) { inner2(n); total = 1; }
#define INNER(n) inner1(n)
#else
#define INNER(n) (void)0
#endif

static void note(n) int n; { INNER(n); total = n; }

static void pair(n, m) int n; int m; {
    INNER(n);
    total = n;
    other = m;
    total = 5;
}

static void typed(int n) {
    INNER(n);
    other = n;
    total = 6;
}

EXPORT int after_note(struct pool *p) {
    note(4);
    return p->count;
}

EXPORT int after_pair(struct pool *p) {
    pair(p->index, 4);
    return p->count;
}

EXPORT int after_typed(struct pool *p) {
    typed(p->index);
    return p->count;
}

EXPORT void done(struct pool *p) {
    note(p->index);
    total = 7;
}
