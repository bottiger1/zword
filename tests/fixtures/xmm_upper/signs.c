/* Signs changed in every lane of a register that a load filled, and numbers
 * that are only moved. Built with gcc 13.3 and cl 19.50, both -O2. */
#include <emmintrin.h>
#ifdef _MSC_VER
#define API __declspec(dllexport) __declspec(noinline)
#else
#define API __attribute__((noinline, noclone))
#endif

int _fltused;

/* A number: cl flips the sign of both lanes. */
API double xs_neg(const double *p) { return -*p; }
API float xs_negf(const float *p) { return -*p; }

/* The same instructions, for a caller that reads the upper lane. */
API __m128d xs_vector(const double *p) {
    return _mm_xor_pd(_mm_load_sd(p), _mm_set1_pd(-0.0));
}
API double xs_upper(const double *p) {
    __m128d v = xs_vector(p);
    return _mm_cvtsd_f64(_mm_unpackhi_pd(v, v));
}

/* A constant a register holds for two uses, one of them a store. */
API void xs_moved(float *out, float x) {
    out[0] = x * 0.3f;
    out[1] = 0.3f;
}

/* A variable of the module is no constant. */
float xs_scale = 0.3f;
API void xs_variable(float *out, float x) {
    out[0] = x * xs_scale;
    out[1] = xs_scale;
}

/* Numbers among zeros, which come from the image as whole vectors. */
struct Row { float v[4]; };
API void xs_rows(struct Row *out) {
    out[0].v[0] = 1.0f; out[0].v[1] = 0.0f; out[0].v[2] = 0.0f; out[0].v[3] = 0.0f;
    out[1].v[0] = 0.0f; out[1].v[1] = 1.0f; out[1].v[2] = 0.5f; out[1].v[3] = 0.0f;
}
