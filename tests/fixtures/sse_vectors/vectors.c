/* SSE and SSE2 vector code for the sse_vectors fixture (see README.md):
   bitwise operations and casts between the vector types, shuffles and
   unpacks, and packed integer arithmetic, compares and packs. */

/* No C library: skip the header that declares _mm_malloc. */
#define __MM_MALLOC_H
#include <emmintrin.h>

/* Bitwise operations and casts. */
__m128 blend(__m128 m, __m128 a, __m128 b) {
    return _mm_or_ps(_mm_and_ps(m, a), _mm_andnot_ps(m, b));
}
__m128 flip_signs(__m128 a, __m128 signs) { return _mm_xor_ps(a, signs); }
__m128d keep_bits(__m128d a, __m128d m) { return _mm_and_pd(a, m); }
__m128 masked_add(__m128 a, __m128 b, __m128i m) {
    return _mm_add_ps(a, _mm_and_ps(b, _mm_castsi128_ps(m)));
}
__m128i less_mask(__m128 a, __m128 b) {
    return _mm_add_epi32(_mm_castps_si128(_mm_cmplt_ps(a, b)), _mm_set1_epi32(1));
}
__m128 zero_four(void) { return _mm_setzero_ps(); }
__m128 select_add(__m128 m, __m128 a, __m128 b) {
    return _mm_add_ps(_mm_or_ps(_mm_and_ps(m, a), _mm_andnot_ps(m, b)), a);
}
__m128d magnitude_sum(__m128d a, __m128d b) {
    return _mm_add_pd(_mm_andnot_pd(_mm_set1_pd(-0.0), a), b);
}
__m128 truncated_product(__m128 a, __m128 b) {
    return _mm_mul_ps(_mm_castsi128_ps(_mm_cvttps_epi32(a)), b);
}
__m128 scaled_low(float x, __m128 b) { return _mm_mul_ps(_mm_set_ss(x), b); }
int low_bits(__m128 a, __m128 b) { return _mm_cvtsi128_si32(_mm_castps_si128(_mm_add_ps(a, b))); }

/* Shuffles. */
__m128 swap_halves(__m128 a, __m128 b) { return _mm_shuffle_ps(a, b, _MM_SHUFFLE(1, 0, 3, 2)); }
__m128 interleave_low(__m128 a, __m128 b) { return _mm_unpacklo_ps(a, b); }
__m128 interleave_high(__m128 a, __m128 b) { return _mm_unpackhi_ps(a, b); }
__m128 high_to_low(__m128 a, __m128 b) { return _mm_movehl_ps(a, b); }
__m128 low_to_high(__m128 a, __m128 b) { return _mm_movelh_ps(a, b); }
__m128 splat(float x) { return _mm_set1_ps(x); }
__m128i rotate_lanes(__m128i a) { return _mm_shuffle_epi32(a, _MM_SHUFFLE(0, 3, 2, 1)); }
float horizontal_sum(__m128 a) {
    __m128 pairs = _mm_add_ps(a, _mm_movehl_ps(a, a));
    __m128 total = _mm_add_ss(pairs, _mm_shuffle_ps(pairs, pairs, 1));
    return _mm_cvtss_f32(total);
}

/* Packed integers. */
__m128i greater32(__m128i a, __m128i b) { return _mm_cmpgt_epi32(a, b); }
__m128i greater16(__m128i a, __m128i b) { return _mm_cmpgt_epi16(a, b); }
__m128i greater8(__m128i a, __m128i b) { return _mm_cmpgt_epi8(a, b); }
__m128i equal32(__m128i a, __m128i b) { return _mm_cmpeq_epi32(a, b); }
__m128i equal16(__m128i a, __m128i b) { return _mm_cmpeq_epi16(a, b); }
__m128i equal8(__m128i a, __m128i b) { return _mm_cmpeq_epi8(a, b); }
__m128i pack_unsigned(__m128i a, __m128i b) { return _mm_packus_epi16(a, b); }
__m128i pack_signed16(__m128i a, __m128i b) { return _mm_packs_epi16(a, b); }
__m128i pack_signed32(__m128i a, __m128i b) { return _mm_packs_epi32(a, b); }
__m128i add_saturate_u8(__m128i a, __m128i b) { return _mm_adds_epu8(a, b); }
__m128i add_saturate_u16(__m128i a, __m128i b) { return _mm_adds_epu16(a, b); }
__m128i sub_saturate_u8(__m128i a, __m128i b) { return _mm_subs_epu8(a, b); }
__m128i sub_saturate_u16(__m128i a, __m128i b) { return _mm_subs_epu16(a, b); }
__m128i add_saturate_i16(__m128i a, __m128i b) { return _mm_adds_epi16(a, b); }
__m128i sub_saturate_i8(__m128i a, __m128i b) { return _mm_subs_epi8(a, b); }
__m128i min_i16(__m128i a, __m128i b) { return _mm_min_epi16(a, b); }
__m128i max_i16(__m128i a, __m128i b) { return _mm_max_epi16(a, b); }
__m128i min_u8(__m128i a, __m128i b) { return _mm_min_epu8(a, b); }
__m128i max_u8(__m128i a, __m128i b) { return _mm_max_epu8(a, b); }
__m128i average_u8(__m128i a, __m128i b) { return _mm_avg_epu8(a, b); }
__m128i average_u16(__m128i a, __m128i b) { return _mm_avg_epu16(a, b); }
__m128i multiply_high(__m128i a, __m128i b) { return _mm_mulhi_epi16(a, b); }
__m128i multiply_high_unsigned(__m128i a, __m128i b) { return _mm_mulhi_epu16(a, b); }
__m128i multiply_even(__m128i a, __m128i b) { return _mm_mul_epu32(a, b); }
__m128i multiply_add(__m128i a, __m128i b) { return _mm_madd_epi16(a, b); }
__m128i sum_differences(__m128i a, __m128i b) { return _mm_sad_epu8(a, b); }
__m128i add_bytes(__m128i a, __m128i b) { return _mm_add_epi8(a, b); }
__m128i sub_quads(__m128i a, __m128i b) { return _mm_sub_epi64(a, b); }
__m128i product16(__m128i a, __m128i b) { return _mm_mullo_epi16(a, b); }
__m128i and_not(__m128i a, __m128i b) { return _mm_andnot_si128(a, b); }
int byte_mask(__m128i a, __m128i b) { return _mm_movemask_epi8(_mm_cmpeq_epi8(a, b)); }
__m128i shift_by(__m128i a, __m128i count) { return _mm_srl_epi32(a, count); }

/* Packed conversions returned in XMM0, and their callers: one reads the
   low lane alone, the other the whole vector. */
__attribute__((noinline)) __m128 convert_for_lane(const __m128i *p) { return _mm_cvtepi32_ps(*p); }
__attribute__((noinline)) __m128 convert_for_vector(const __m128i *p) { return _mm_cvtepi32_ps(*p); }
float halved_first(const __m128i *p) { return _mm_cvtss_f32(convert_for_lane(p)) * 0.5f; }
void store_converted(float *out, const __m128i *p) { _mm_storeu_ps(out, convert_for_vector(p)); }

int entry(void) { return 0; }
