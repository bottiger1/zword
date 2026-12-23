#include "ends.h"

num (*pointer)(num, num);
volatile num seen;

static NOINLINE num keep(num a, num b) { return a ^ b * 3 ^ seen; }
static NOINLINE num keep_one(num a) { return a * 7 ^ seen; }

/* Uses many registers, those of arguments among them. One of these stands
 * right behind each function below that cannot go on at its end: the
 * compiler puts nothing there, no return and no trap. */
#define FILLS(name)                                                           \
    static NOINLINE num name##_() {                                           \
        num a = seen, b = seen, c = seen, d = seen, e = seen, f = seen;       \
        return (a ^ b) * (c ^ d) * (e ^ f) + a + b * 3 + c * 5 + d * 7 + e * 9 + f * 11; \
    }                                                                         \
    EXPORT num name() { return name##_() + 1; }

/* These leave the argument registers but the first alone. */
static NOINLINE void off_end(num kind) {
    switch (kind) {
    case 0: seen = 1; return;
    case 1: seen = 7; return;
    }
    seen = 9;
    UNREACHABLE;
}
FILLS(fills)

[[noreturn]] static NOINLINE void stop() {
    seen = 4;
    UNREACHABLE;
}
FILLS(fills_2)

static NOINLINE void may_stop(num kind) {
    if (kind != 5) {
        seen = 1;
        return;
    }
    stop();
}
FILLS(fills_3)

/* This one calls through a pointer, so the compiler takes every argument
 * register for lost over a call of it, and then ends like the others. */
static NOINLINE void loses(num kind) {
    switch (kind) {
    case 0: seen = pointer(1, 2); return;
    case 1: seen = 7; return;
    }
    seen = 9;
    UNREACHABLE;
}
FILLS(fills_4)

extern "C" NOINLINE num over_end(num a, num b) {
    off_end(seen);
    return keep(a, b);
}
extern "C" NOINLINE num over_stop(num a, num b) {
    may_stop(seen);
    return keep(a, b);
}
extern "C" NOINLINE num after_loss(num a, num b) {
    loses(seen);
    return keep_one(a);
}
