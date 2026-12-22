// A float or a double in the low lane of a register, moved as a number and
// as bits. See README.md.
#include <stdint.h>
#include <emmintrin.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define NOINLINE __attribute__((noipa))
#endif
#define API extern "C" NOINLINE

struct Mix { int n; float f; double d; union { float f; int i; } u; uint32_t bits; uint64_t wide; float v[4]; };

API void put_f(Mix *m, float value) { m->f = value; }
API void put_d(Mix *m, double value) { m->d = value; }
API void put_union(Mix *m, float value) { m->u.f = value; }
API void put_at(Mix *m, float value, uint64_t i) { m->v[i] = value; }
API void put_second(Mix *m, float a, float b) { m->f = b; m->v[2] = a; }
API uint32_t bits_f(float value) { return (uint32_t)_mm_cvtsi128_si32(_mm_castps_si128(_mm_set_ss(value))); }
API uint64_t bits_d(double value) { return (uint64_t)_mm_cvtsi128_si64(_mm_castpd_si128(_mm_set_sd(value))); }
API void put_bits_f(Mix *m, float value) { m->bits = (uint32_t)_mm_cvtsi128_si32(_mm_castps_si128(_mm_set_ss(value))); }
API void put_bits_d(Mix *m, double value) { m->wide = (uint64_t)_mm_cvtsi128_si64(_mm_castpd_si128(_mm_set_sd(value))); }
API float same_f(int n, float value) { return value; }
API double same_d(int n, double value) { return value; }
API float pass_f(Mix *m, float value) { put_f(m, value); return m->f + value; }
API double pass_d(Mix *m, double value) { put_d(m, value); return m->d + value; }
API int less_f(Mix *m, float value) { return m->f < value ? m->n : 0; }
API int equal_d(Mix *m, double value) { return m->d == value; }
API float local_f(Mix *m, float value, int n) {
    float kept = value;
    for (int i = 0; i < n; i++) kept = kept * 0.5f + m->v[i & 3];
    m->f = kept;
    return kept;
}
API double local_d(Mix *m, double value) {
    double kept = value * m->d;
    put_d(m, kept);
    m->d = kept;
    return kept;
}
API void move_f(Mix *to, const Mix *from) { to->f = from->u.f; to->d = from->d; }
API void both(Mix *m, float value) { m->f = value; m->v[1] = value; m->u.f = value * 2; }
API void one_lane(Mix *m, __m128 value) { m->f = _mm_cvtss_f32(value); m->v[0] = _mm_cvtss_f32(_mm_shuffle_ps(value, value, 1)); }
