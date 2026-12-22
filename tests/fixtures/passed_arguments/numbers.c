/* Calls of the math library, whose declarations say which registers they
 * take, and a call of a function of the image's own with a number and stale
 * integer registers. */
#include <math.h>

#ifdef _MSC_VER
#define API __declspec(dllexport)
#define KEPT __declspec(noinline)
#else
#define API __attribute__((visibility("default")))
#define KEPT __attribute__((noipa))
#endif

struct sample {
    int count;
    float base, scale;
};

/* At -O2 GCC computes the root itself and calls sqrtf only for its errno
 * value, after the argument was compared with zero. */
API float below_root(int n, struct sample *s, float a) { return a * s->scale - sqrtf(s->base); }

/* The integer comes second in the declaration and first in its registers. */
API float scaled(float a, int n) { return ldexpf(a, n) + 1.0f; }

/* The function's own parameters, handed on where they came. */
API double turn(double y, double x) { return atan2(y, x) + 1.0; }

/* The two swapped. */
API double swapped(double y, double x) { return fmod(x, y) + 1.0; }

KEPT float doubled(float x, int n) { return n > 3 ? x * 2 : x; }
API float doubled_size(struct sample *s, int n) { return doubled(fabsf(s->base), n) + 1.0f; }

/* A number the function also computed with, for a callee nobody knows. */
API float (*unknown)(float);
API int asked(struct sample *s, float a) {
    float sum = a + s->base;
    s->scale = sum * 2;
    return unknown(sum) > 0.25f;
}

/* Integer registers kept over a call, beside a number for a callee that
 * takes nothing else. */
KEPT float halved(float x) { return x * 0.5f; }
API float kept_beside(struct sample *s, struct sample *t) {
    float root = sqrtf(s->base);
    t->scale = s->scale;
    s->base = 1.0f;
    return halved(root + 2.0f);
}
