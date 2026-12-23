/* `says` names a string, then keeps its result in RAX over the call of `note`,
 * which returns nothing and leaves RAX alone (GCC's -fipa-ra). */
#define NOINLINE __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))

struct pool {
    int index;
    int count;
};

volatile int total;
const char *volatile said;

static NOINLINE void note(int n) {
    total = n;
}

EXPORT int says(struct pool *p) {
    int index = p->index;
    said = "the pool is counted";
    p->count = 0;
    note(3);
    return index;
}
