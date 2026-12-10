/* SSE4.1 rounding and packed integer extensions, compiled for the
   sse4_round fixture (see README.md): the C rounding functions the
   compiler builds ROUNDSS and ROUNDSD for, and the extension intrinsics. */

/* No C library: skip the header that declares _mm_malloc. */
#define __MM_MALLOC_H
#include <smmintrin.h>

float floor_single(float x) { return __builtin_floorf(x); }
double ceil_double(double x) { return __builtin_ceil(x); }
float trunc_single(float x) { return __builtin_truncf(x); }
double rint_double(double x) { return __builtin_rint(x); }
double nearbyint_double(double x) { return __builtin_nearbyint(x); }
float roundeven_single(float x) { return __builtin_roundevenf(x); }
double floor_sum(double a, double b) { return __builtin_floor(a + b) * 0.5; }

__m128i widen_bytes(__m128i v) { return _mm_cvtepi8_epi16(v); }
__m128i widen_words_unsigned(__m128i v) { return _mm_cvtepu16_epi32(v); }
__m128i widen_dwords(__m128i v) { return _mm_cvtepi32_epi64(v); }
__m128i widen_loaded(const int *p) {
    return _mm_cvtepu8_epi32(_mm_cvtsi32_si128(*p));
}

int entry(void) { return 0; }
