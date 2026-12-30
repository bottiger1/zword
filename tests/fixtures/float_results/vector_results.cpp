// The low lane of a vector a function returns, and a number one returns.
#include <emmintrin.h>
struct lanes {
    float a, b;
    float v[4];
};
int seen;

__attribute__((noinline, noclone)) static __m128 negated(const lanes *s)
{
    seen++;
    return _mm_xor_ps(_mm_load_ss(&s->b), _mm_set1_ps(-0.0f));
}

__attribute__((noinline, noclone)) static float doubled(const lanes *s)
{
    seen++;
    return s->b + s->b;
}

extern "C" void lane_of_vector(lanes *s) { s->v[2] = _mm_cvtss_f32(negated(s)); }

extern "C" void number(lanes *s) { s->v[2] = doubled(s); }
