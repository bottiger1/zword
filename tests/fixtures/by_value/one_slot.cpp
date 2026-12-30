// Callees that load a stack parameter and also hand on its address, and one
// that aligns its own stack pointer and has an array of variable length: no
// structure is passed by value here.
#define API extern "C" __attribute__((visibility("default")))
#define SEPARATE __attribute__((noipa))

API void look(const void *);
API long other(long);
API void fill(long *);

static SEPARATE long seven(long a, long b, long c, long d, long e, long f, long g) {
    long r = g * 3 + a;
    look(&g);
    return r + g + b + c + d + e + f;
}
static SEPARATE long eight(long a, long b, long c, long d, long e, long f, long g, long h) {
    look(&h);
    return a + b + c + d + e + f + g;
}
// No symbol says how many parameters it has; it hands on the seventh by its
// address and never reads the eighth.
extern "C" __attribute__((noipa, visibility("hidden"))) long ignores_last(
    long a, long b, long c, long d, long e, long f, long g, long h) {
    long r = g;
    look(&g);
    return r + b;
}
static SEPARATE long aligned_and_variable(long a, long n) {
    alignas(64) long own[8];
    long more[n];
    fill(own);
    fill(more);
    return own[n & 7] + more[a];
}

API long jump_seven(long a, long b, long c, long d, long e, long f, long g) {
    return seven(b, a, c, d, e, f, g);
}
API long call_seven(long a, long b) {
    other(a);
    return seven(b, a, 1, 2, 3, 4, b + 1) + 1;
}
API long call_eight(long a, long b, long c) {
    other(a);
    return eight(b, a, 1, 2, 3, 4, b + 1, c) + 1;
}
API long call_ignores_last(long a, long b, long g) {
    return ignores_last(b, a, 1, 2, 3, 4, g, a) + 1;
}
API long none_aligned_and_variable(long a, long n) { return aligned_and_variable(a, n) + 1; }
