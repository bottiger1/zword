/* `fade` returns nothing and takes no number, but one of its paths leaves a
 * number in XMM0 and the other what was there. Its callers pass it two
 * arguments: the result of `scale`, which they have read and which is still
 * in XMM0, is no proven third one.
 * Built by build.sh; not run. */
#define NI __attribute__((noinline, noclone))
volatile int whole;
NI float scale(float *p) {
    whole = 1;
    return p[1] * p[2];
}
NI void fade(float *p, int i) {
    if (i > 3) p[1] = p[2] * p[3];
}
int stored(float *p, float *n) {
    float t = scale(n);
    n[2] = t;
    fade(p, 7);
    p[5] = 1;
    return 3;
}
int compared(float *p, float *n) {
    float t = scale(n);
    if (t > 1.0f) fade(p, 7);
    return 3;
}
