// The functions called here never name XMM0. GCC (-fipa-ra, part of -O2) keeps
// the caller's own number there over the first two calls.
#define API extern "C" __attribute__((visibility("default")))

static __attribute__((noinline)) int sum(const int *a) {
    int s = 0;
    for (int i = 0; i < 8; i++) s = s * 3 + a[i];
    return s;
}
API int summed(int *b, float x, int n) {
    int r = sum(b);
    if (x > ((float *)b)[10]) b[1] = 0;
    return r + n;
}

static __attribute__((noinline)) int second(const int *a) { return a[1]; }
API int seconded(int *b, float x, int n) {
    int r = second(b);
    ((float *)b)[2] = x * 2;
    return r + n;
}

// This one returns the double it was given; what is in RAX is left over.
static __attribute__((noinline)) double counted(double x, long *n) {
    *n = *n * 5 + 1;
    return x;
}
API double doubled(double x, double y, long *n) { return counted(y, n) * 2 + x; }
