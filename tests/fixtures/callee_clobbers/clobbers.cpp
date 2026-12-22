#include "clobbers.h"

num (*pointer)(num);
num (*pointer2)(num, num);
volatile num seen;
#ifdef _MSC_VER
__declspec(thread) num local;
#else
__attribute__((visibility("default"))) __thread num local;
#endif

/* The compiler sees that `note` leaves every argument register alone. */
static NOINLINE void note() { seen = 3; }

static NOINLINE void chain() { note(); seen = 6; }

/* These lose the second argument's register on one path, where they put
 * another value in it: a call through a pointer, a loop that does not end. */
static NOINLINE void calls() { if (seen == 5) seen = pointer2(1, 2); }
static NOINLINE void ends() {
    if (seen == 5) for (;;) two(1, 2);
    seen = 1;
}

/* `b` is read nowhere, and no register holds it for a purpose after the
 * call of `atoll`, whose code no compiler sees. */
extern "C" NOINLINE num then_import(num a, num b) {
    seen = atoll((const char *)a);
    return one(5) + 1;
}
extern "C" NOINLINE num then_pointer(num a, num b) {
    seen = atoll((const char *)a);
    return pointer(5) + 1;
}
extern "C" NOINLINE num then_seen(num a, num b) {
    note();
    seen = atoll((const char *)a);
    note();
    return one(5) + 1;
}

/* `b` goes to `two`, whatever was called before. */
extern "C" NOINLINE num one_path(num a, num b) {
    if (a == 3) seen = atoll("7");
    return two(9, b) + 1;
}
extern "C" NOINLINE num over_seen(num a, num b) {
    note();
    return two(a, b) + 1;
}
extern "C" NOINLINE num over_known(num a, num b) {
    seen = atoll((const char *)a);
    return two(5, b) + 1;
}
extern "C" NOINLINE num tls(num a, num b) {
    local = 5;
    return two(a, b) + 1;
}

extern "C" NOINLINE num then_calls(num a, num b) {
    calls();
    return one(5) + 1;
}
extern "C" NOINLINE num then_ends(num a, num b) {
    ends();
    return one(5) + 1;
}
extern "C" NOINLINE num over_chain(num a, num b) {
    chain();
    return two(5, b) + 1;
}
/* `b` goes on in the register of the first argument. */
static NOINLINE num takes(num x) { return x * 7 + seen; }
extern "C" NOINLINE num over_moved(num a, num b) {
    note();
    return takes(b) ^ 3;
}
