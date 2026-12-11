/* AVX-512 operand decorations: the two builds (-DEDIT_decor) differ in one
   per function. rc: rounding to nearest vs toward zero. bc: a full load vs a
   broadcast element. mz: merge vs zero masking. sa: comparing with and
   without suppressed exceptions. em: no mask vs a zeroing mask. */
#include <immintrin.h>
#define K512 __attribute__((target("avx512f"), noinline, visibility("default")))
#ifdef EDIT_decor
#define A(o, n) n
#else
#define A(o, n) o
#endif
K512 __m512 rc(__m512 a, __m512 b) { return _mm512_add_round_ps(a, b, A(_MM_FROUND_TO_NEAREST_INT, _MM_FROUND_TO_ZERO) | _MM_FROUND_NO_EXC); }
K512 __m512 bc(__m512 a, const float *p) { return _mm512_add_ps(a, A(_mm512_loadu_ps(p), _mm512_set1_ps(*p))); }
K512 __m512 mz(__m512 a, __m512 b, __mmask16 k) { return A(_mm512_mask_add_ps(a, k, a, b), _mm512_maskz_add_ps(k, a, b)); }
K512 __mmask16 sa(__m512 a, __m512 b) { return A(_mm512_cmp_ps_mask(a, b, 1), _mm512_cmp_round_ps_mask(a, b, 1, _MM_FROUND_NO_EXC)); }
K512 void em(void) { __asm__ volatile(A("{evex} vaddps %xmm2,%xmm1,%xmm0", "vaddps %xmm2,%xmm1,%xmm0{%k1}{z}")); }
