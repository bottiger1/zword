/* Shifts of every lane of a register by a constant count. */
#include <emmintrin.h>
#ifdef _MSC_VER
int _fltused;
#define X __declspec(dllexport)
#else
#define X __attribute__((visibility("default")))
#endif
X __m128i left16(const __m128i *p) { return _mm_slli_epi16(p[0], 3); }
X __m128i left32(const __m128i *p) { return _mm_slli_epi32(p[0], 31); }
X __m128i left64(const __m128i *p) { return _mm_slli_epi64(p[0], 52); }
X __m128i right16(const __m128i *p) { return _mm_srli_epi16(p[0], 15); }
X __m128i right32(const __m128i *p) { return _mm_srli_epi32(p[0], 23); }
X __m128i right64(const __m128i *p) { return _mm_srli_epi64(p[0], 32); }
X __m128i signed16(const __m128i *p) { return _mm_srai_epi16(p[0], 8); }
X __m128i signed32(const __m128i *p) { return _mm_srai_epi32(p[0], 31); }
/* a register that is shifted and also read before the shift, twice */
X void signs(__m128 *o, const __m128 *p, const __m128i *n) {
    __m128i odd = _mm_slli_epi32(n[0], 31);
    o[0] = _mm_xor_ps(p[0], _mm_castsi128_ps(odd));
    o[1] = _mm_castsi128_ps(_mm_add_epi32(_mm_srli_epi32(n[0], 4), n[0]));
}
/* one lane of the result is a plain shift */
X int lane(const __m128i *p) { return _mm_cvtsi128_si32(_mm_srli_epi32(p[0], 5)); }
