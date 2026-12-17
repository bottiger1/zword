/* See zero_twin_a.c: this pick is removed. */
static __attribute__((noipa)) long pick(long a, long b) { return a * 5 - b; }
long twin_use(long a) { return pick(a, 3) + 2; }
