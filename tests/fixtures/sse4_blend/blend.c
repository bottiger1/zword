/* The SSE4.1 dot product and variable blends, compiled for the sse4_blend
   fixture (see README.md). */

#include <smmintrin.h>

#ifdef _MSC_VER
#define API __declspec(dllexport)
int _fltused;
#else
#define API __attribute__((visibility("default")))
#endif

API float dot3(const float *a, const float *b) {
    return _mm_cvtss_f32(_mm_dp_ps(_mm_loadu_ps(a), _mm_loadu_ps(b), 0x71));
}

API void dot_spread(float *out, const float *a, const float *b) {
    _mm_storeu_ps(out, _mm_dp_ps(_mm_loadu_ps(a), _mm_loadu_ps(b), 0x7f));
}

API void dot_mixed(float *out, const float *a, const float *b) {
    __m128 sum = _mm_dp_ps(_mm_loadu_ps(a), _mm_loadu_ps(b), 0x9a);
    _mm_storeu_ps(out, _mm_sub_ps(sum, _mm_loadu_ps(a)));
}

API void pick(float *out, const float *a, const float *b, const float *m) {
    _mm_storeu_ps(out, _mm_blendv_ps(_mm_loadu_ps(a), _mm_loadu_ps(b), _mm_loadu_ps(m)));
}

API void pick_double(double *out, const double *a, const double *b, const double *m) {
    _mm_storeu_pd(out, _mm_blendv_pd(_mm_loadu_pd(a), _mm_loadu_pd(b), _mm_loadu_pd(m)));
}

/* The mask is a comparison. */
API void smaller(float *out, const float *a, const float *b) {
    __m128 x = _mm_loadu_ps(a), y = _mm_loadu_ps(b);
    _mm_storeu_ps(out, _mm_blendv_ps(x, _mm_add_ps(y, y), _mm_cmplt_ps(y, x)));
}

/* One value is the mask and what the lanes without a sign keep. */
API void no_negative(float *out, const float *a, const float *b) {
    __m128 x = _mm_loadu_ps(a);
    _mm_storeu_ps(out, _mm_blendv_ps(x, _mm_loadu_ps(b), x));
}

/* What the blend reads is needed again behind it. */
API void both(float *out, const float *a, const float *b, const float *m) {
    __m128 x = _mm_loadu_ps(a), y = _mm_loadu_ps(b), z = _mm_loadu_ps(m);
    __m128 r = _mm_blendv_ps(x, y, z);
    _mm_storeu_ps(out, _mm_add_ps(_mm_mul_ps(r, x), _mm_mul_ps(y, z)));
}
