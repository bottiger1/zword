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

static void note(n) int n; { total = n; }

static void pair(n, m) int n; int m; {
    total = n;
    other = m;
    total = 5;
}

static void typed(int n) {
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
