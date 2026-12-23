#include <emmintrin.h>
#ifdef _MSC_VER
int _fltused;
#define X __declspec(dllexport)
#define N __declspec(dllexport) __declspec(noinline)
#else
#define X __attribute__((visibility("default")))
#define N __attribute__((visibility("default"), noinline, noipa))
#endif
typedef union { __m128 v; float f[4]; } lanes;
typedef union { float f; unsigned u; } cell;
int calls;
N void other(int n) { calls += n; }
N float all(const lanes *p) { return p->f[0] + p->f[3]; }

/* a number loaded into a register and spilled whole, then read as lanes */
X float spilled(const float *p, int n) {
    volatile lanes a;
    a.v = _mm_load_ss(p);
    other(n);
    return a.f[0] * a.f[0] + a.f[1];
}
/* the same, and the register is read whole after the call */
X float whole(const float *p, float *out, int n) {
    volatile lanes a;
    a.v = _mm_load_ss(p);
    other(n);
    _mm_storeu_ps(out, a.v);
    return a.f[0] * a.f[0] + a.f[1];
}
/* an integer in the low lane, read as one more often than as a number */
X unsigned counted(const unsigned *p, int n) {
    volatile union { __m128i v; float f[4]; unsigned u[4]; } a;
    a.v = _mm_cvtsi32_si128(*p);
    other(n);
    return a.u[0] / 3 + (a.u[0] >> 5) + (a.f[0] > 1.0f);
}

/* pointers the image keeps, to cells; loaded again after each call */
static cell *numbers, *mixed, *integers, *replaced;
static char *bytes;
X void set(cell *a, cell *b, cell *c, cell *d, char *e) {
    numbers = a; mixed = b; integers = c; replaced = d; bytes = e;
}
X void scaled(float *out) {
    out[0] = numbers[5].f * 3.0f;
    other(1);
    out[1] = numbers[3].f * 5.0f;
    other(4);
}
/* two numbers and an integer */
X void both(float *out, unsigned *bits) {
    out[0] = mixed[5].f * 3.0f;
    other(1);
    *bits = mixed[2].u >> 3;
    other(2);
    out[1] = mixed[3].f * 5.0f;
    other(4);
}
/* the pointer itself is given back as an integer */
X long long given(float *out) {
    out[0] = numbers[5].f * 3.0f;
    other(1);
    out[1] = numbers[3].f * 5.0f;
    other(2);
    out[2] = numbers[4].f * 7.0f;
    return (long long)numbers;
}
/* a number and two integers */
X void fewer(float *out, unsigned *bits) {
    bits[0] = integers[2].u >> 3;
    other(1);
    out[0] = integers[5].f * 3.0f;
    other(2);
    bits[1] = integers[4].u >> 5;
    other(4);
}
/* the pointer itself is written too */
X void moved(float *out, cell *next) {
    out[0] = replaced[5].f * 3.0f;
    other(1);
    out[1] = replaced[3].f * 5.0f;
    replaced = next;
}
/* numbers at no whole number of elements */
X void unaligned(float *out) {
    out[0] = *(float *)(bytes + 6) * 3.0f;
    other(1);
    out[1] = *(float *)(bytes + 9) * 5.0f;
    other(4);
}
