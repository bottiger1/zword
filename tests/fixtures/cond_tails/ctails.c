/* Functions that leave by a conditional jump to another function, for the
   cond_tails fixture (see README.md). */

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("protected")))
#endif
#define NOINLINE __attribute__((noinline))

static volatile long sink;

/* Exported, so a stripped image still names its start; it has a frame,
   so the PE image gives it an exception-directory row. */
EXPORT NOINLINE long scale(long a, long b) {
    long r = 0;
    for (long i = 0; i < b; i++) {
        r += a * i;
        sink = r;
    }
    return r;
}

/* Exported leaf: no exception-directory row. */
EXPORT NOINLINE long twice(long a, long b) { return a * 2 + b; }

/* Hidden leaf: nothing but its code and, in the ELF image, its unwind row
   says where it starts. */
NOINLINE long hidden(long a, long b) { return a * 3 - b; }

/* The test that picks `scale` jumps there: the call is in tail position. */
EXPORT NOINLINE long pick(long a, long b) {
    if (a > 10)
        return scale(a, b);
    return a + b;
}

/* A conditional jump to an exported leaf. */
EXPORT NOINLINE long pick_leaf(long a, long b) {
    if (a < 0)
        return twice(a, b);
    return b - a;
}

/* A conditional jump to a function only its unwind row (ELF) or nothing
   (PE) declares. */
EXPORT NOINLINE long pick_hidden(long a, long b) {
    if (a > b)
        return hidden(a, b);
    return a ^ b;
}

EXPORT long entry(long k) {
    return pick(k, k + 1) + pick_leaf(k, 2) + pick_hidden(k, 3);
}
