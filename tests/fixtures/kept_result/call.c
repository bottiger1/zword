/* `says` and `kept` keep what `count` returned in RAX over the call of `note`,
 * which returns nothing and leaves RAX alone (GCC's -fipa-ra) but writes XMM0:
 * the code of `note` alone may as well return a number there, and what a call
 * left in RAX is no sign of a result. `done` keeps nothing. */
#define NOINLINE __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))

struct pool {
    int index;
    int count;
    float rate;
};

volatile int total;
volatile float share;
const char *volatile said;

static NOINLINE int count(struct pool *p) {
    return p->index * p->count;
}

static NOINLINE void note(struct pool *p) {
    share = p->rate * 3.0f;
}

EXPORT int kept(struct pool *p) {
    int found = count(p);
    note(p);
    return found;
}

EXPORT int says(struct pool *p) {
    int found = count(p);
    said = "the pool is counted";
    note(p);
    return found;
}

EXPORT void done(struct pool *p) {
    note(p);
    total = 7;
}
