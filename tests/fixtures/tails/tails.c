/* Functions whose branches end in the same code, for the tails fixture
   (see README.md). */

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
#define NOINLINE __attribute__((noinline))

static volatile long sink;

NOINLINE void note(long *p, long k) { sink = p[0] + k; }
NOINLINE void mark(long *p, long k) { sink = p[1] - k; }
NOINLINE void finish(long *p, long k) { sink = p[2] * k; }

/* Both arms end in the same tail call; the second arm has an `if` of its
   own. */
EXPORT NOINLINE void both_arms(long *p, long k) {
    if (p[0] != k) {
        note(p, k);
    } else {
        p[2] = 0;
        if (p[1] != 0) mark(p + 1, k);
    }
    finish(p, k);
}

/* A plain diamond whose join is a tail call. */
EXPORT NOINLINE void diamond(long *p, long k) {
    if (p[0] > k)
        note(p, k);
    else
        mark(p, k);
    finish(p, k);
}

/* Two tests that reach the same call, then one return: the return's
   load is code the function has once. */
EXPORT NOINLINE long checked(long *p, long i) {
    if (i < 0 || i >= p[0])
        note(p, i);
    return p[i + 1];
}

EXPORT long entry(long k) {
    long block[4] = {k, k + 1, k + 2, k + 3};
    both_arms(block, k);
    diamond(block, k);
    return sink + checked(block, k);
}
