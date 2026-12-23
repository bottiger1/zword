#ifdef _MSC_VER
#include <emmintrin.h>
int _fltused;
#define X __declspec(dllexport)
#define N __declspec(dllexport) __declspec(noinline)
#else
#include <emmintrin.h>
#define X __attribute__((visibility("default")))
#define N __attribute__((visibility("default"), noinline, noipa))
#endif
struct vec { float x, y, z, w; };
struct node { int kind; int pad[3]; struct vec at, to; float k; int n; };
/* four fields copied at once beside fields read one by one */
X void place(struct node *d, const struct node *s) {
    _mm_storeu_ps(&d->at.x, _mm_loadu_ps(&s->to.x));
    d->k = s->to.x * s->k + s->to.y;
    d->to.z = s->at.z - s->k;
    d->n = s->n;
}
/* two fields copied as 8 bytes, and read as numbers */
X float two(struct node *d, const struct node *s) {
    _mm_storel_pi((__m64 *)&d->at.x, _mm_loadl_pi(_mm_setzero_ps(), (const __m64 *)&s->at.x));
    d->kind = s->kind;
    d->to.x = s->at.x * s->at.y;
    d->to.y = s->at.x + s->k;
    return s->at.y - s->k;
}
/* one byte of a field that is also read whole */
X int low(struct node *d) {
    int n = d->n;
    d->kind = n + 1;
    d->k = d->at.x * d->at.y;
    return *((volatile unsigned char *)&d->n + 1);
}
/* the address of a field given to a function */
N float length2(const struct vec *v) { return v->x * v->x + v->y * v->y + v->z * v->z; }
X void measure(struct node *d) {
    float a = length2(&d->at);
    float b = length2(&d->to);
    d->k = a - b;
    d->n = d->kind + 1;
}
/* a pointer that steps to the next structure is no single one */
X float walk(const struct node *p, int n) {
    float s = 0;
    for (; n; n--, p++) s = s * p->k + p->at.x * p->to.y;
    return s;
}
/* a structure at a variable distance: its fields are its own */
X void pick(struct node *a, int i, float v) {
    struct node *p = a + i;
    a->n = i;
    a->k = v;
    p->at.x = v * p->k;
    p->at.y = v + p->at.z;
    p->n = p->kind;
}
/* a double handed to a function and returned by one */
N double half(double x) { return x * 0.5; }
X double twice(double *p, float k) {
    double r = half(p[0] + p[1]);
    p[2] = r;
    return half(r * k);
}
