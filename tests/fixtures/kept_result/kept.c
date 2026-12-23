/* `note` returns nothing and leaves RAX alone, which the compiler knows
 * when it compiles its callers (GCC's -fipa-ra, MSVC's link-time code
 * generation). `kept` keeps its result and `reset`, `plain` and `says` keep
 * `p` in RAX over the call. `done` returns nothing and reads nothing back: what
 * RAX holds after its call is no value of the program. */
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

static NOINLINE void note(int n) {
    total = n;
}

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
