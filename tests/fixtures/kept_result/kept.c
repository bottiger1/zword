/* `note` returns nothing and leaves RAX alone, which the compiler knows
 * when it compiles its callers (GCC's -fipa-ra, MSVC's link-time code
 * generation). `kept` keeps its result and `reset`, `plain` and `says` keep
 * `p` in RAX over the call. `done` returns nothing and reads nothing back: what
 * RAX holds after its call is no value of the program.
 * With DEEP, `note` calls a chain of functions that leave RAX alone too: the
 * compiler sees through it, zword looks two calls deep. */
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT __declspec(dllexport)
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))
#endif

struct pool {
    int index;
    int count;
    int cells[6];
};

volatile int total;
const char *volatile said;

#ifdef DEEP
static NOINLINE void inner3(int n) {
    total = n;
}

static NOINLINE void inner2(int n) {
    inner3(n);
    total = 2;
}

static NOINLINE void inner1(int n) {
    inner2(n);
    total = 1;
}

static NOINLINE void note(int n) {
    inner1(n);
    total = 0;
}
#else
static NOINLINE void note(int n) {
    total = n;
}
#endif

EXPORT int kept(struct pool *p) {
    int index = p->index;
    p->count = 0;
    note(3);
    return index;
}

EXPORT void reset(struct pool *p) {
    note(p->index);
    p->count = 0;
    p->index = 1;
}

EXPORT int plain(struct pool *p) {
    note(4);
    return p->count;
}

EXPORT void done(struct pool *p) {
    note(p->index);
    total = 7;
}

EXPORT int says(struct pool *p) {
    said = "the pool is counted";
    note(4);
    return p->count;
}
