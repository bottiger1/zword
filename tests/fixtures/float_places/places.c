/* Scalar floating point kept in fields, globals, locals and stack slots,
   beside values that are not. See README.md. */
#include <xmmintrin.h>
typedef unsigned int u32;
double fabs(double);
#ifdef _MSC_VER
#define API __declspec(dllexport) __declspec(noinline)
#define KEEP __declspec(noinline)
#pragma intrinsic(fabs)
int _fltused = 0;
#else
#define API __attribute__((visibility("default"), noinline))
#define KEEP __attribute__((noinline, noclone, visibility("hidden")))
#endif

struct body {
    float scale; /* 0 */
    float mass;  /* 4 */
    float drag;  /* 8 */
    u32 id;      /* c */
    float speed; /* 10 */
    double span; /* 18 */
};

volatile int ticks;
KEEP void tick(void) { ticks++; }

/* Loads, arithmetic and a store of one struct. */
API void thrust(struct body *b) { b->speed = b->scale * b->mass + b->drag; }

/* Sign change and absolute value of a load. */
API void flip(struct body *b) {
    b->scale = -b->mass;
    b->span = fabs(b->span);
}

/* `id` is only copied: nothing says it is a float. */
API void adopt(struct body *b, const struct body *from) {
    b->mass = from->mass * 2.0f;
    b->id = from->id;
}

/* The bits of a float, as an integer: no conversion. */
API u32 mixed_bits(struct body *b) {
    union { float f; u32 u; } bits;
    b->mass = b->mass + 1.0f;
    bits.f = b->mass;
    return bits.u * 0x9e3779b1u;
}

/* Two floats that change places on each trip. */
API float steps(float a, float b, int n) {
    while (n-- > 0) {
        float next = b + 1.5f;
        b = a;
        a = next;
    }
    return a - b;
}

/* The same with nothing computed: the values change places and stay what
   they are. */
API void trade(float *p, int n) {
    float a = p[0] * 0.5f, b = p[1] * 0.25f;
    do {
        float held = a;
        a = b;
        b = held;
        p += 2;
        p[0] = a;
        p[1] = b;
    } while (--n > 0);
}

/* The first operand of a false compare does not reach the result: a NaN on
   either side picks `b`. */
API float lower(const float *a, const float *b) { return *a < *b ? *a : *b; }

/* The lanes above the scalar are the caller's. */
API __m128 scale_low(__m128 v, const float *k) { return _mm_mul_ss(v, _mm_load_ss(k)); }

/* Writable: its value is not known. */
float gain = 1.25f;
API void amplify(struct body *b) {
    b->speed = b->mass * gain;
    gain = gain + 0.5f;
}

/* A float live over a call. */
API void across(struct body *b, float a) {
    float held = a * b->scale;
    tick();
    b->speed = held + b->drag;
}


/* A sign mask of one lane, loaded as a lane is. */
const u32 signs[4] = {0x80000000u, 0x7fffffffu, 1u, 2u};
API float turned(const struct body *b) {
    __m128 mask = _mm_load_ss((const float *)&signs[0]);
    return _mm_cvtss_f32(_mm_xor_ps(_mm_load_ss(&b->mass), mask));
}

/* Two lanes negated and stored at once, and the low one read as a float: the
   register holds both. */
API u32 turn_pair(float *to, const float *from, long long at) {
    float low = -from[at], high = -from[at + 1];
    to[at] = low;
    to[at + 1] = high;
    return (low > from[8] ? low : from[8]) > 0.25f;
}
