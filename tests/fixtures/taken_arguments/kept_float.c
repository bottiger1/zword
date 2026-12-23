/* Numbers the caller keeps in an XMM register over a call. */
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT __declspec(dllexport)
int _fltused = 0;
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))
#endif

/* The compiler sees that this touches XMM0 alone. */
NOINLINE static void scale(float *s) { s[5] = s[0] * s[4]; }
/* It leaves its numbers in place too, and reads the last. */
NOINLINE static void mix(float *s, float a, float b, float c) {
    s[5] = s[0] * a;
    s[6] = s[4] * b;
    s[7] = s[3] * c;
}

/* `before` waits in the register of a fourth argument that `scale` does not
 * have; `x` and `y` stay where they came in. */
EXPORT float keeps_over(float *s, float x, float y) {
    float before = s[1];
    scale(s);
    s[1] = x;
    return before - y;
}
/* The same with a callee that takes it. */
EXPORT float hands_and_keeps(float *s, float x, float y) {
    float before = s[1];
    mix(s, x, y, before);
    s[1] = x;
    return before - y;
}
