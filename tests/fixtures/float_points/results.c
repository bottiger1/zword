#include <emmintrin.h>
int _fltused;
#define X __declspec(dllexport)
#define N __declspec(dllexport) __declspec(noinline)
N float half(const float *p) { return p[0] * 0.5f + p[1]; }
N double third(const double *p) { return p[0] * 3.0 + p[1]; }
/* the sign mask is applied to the whole register */
X void negated(float *o, const float *p) { o[1] = -half(p); }
X void negatedd(double *o, const double *p) { o[1] = -third(p); }
/* the low lane spread over the register */
X void spread(float *o, const float *p) { _mm_storeu_ps(o, _mm_set1_ps(half(p))); }
/* widened with an instruction that reads two lanes */
X void widened(double *o, const float *p) { o[1] = (double)half(p) * o[2]; }
/* one caller stores all four lanes quarter leaves in XMM0 */
N float quarter(const float *p) { return p[0] * 0.25f + p[1]; }
typedef __m128(__vectorcall *lanes)(const float *);
X void whole(float *o, const float *p) { _mm_storeu_ps(o, ((lanes)quarter)(p)); }
X void other(float *o, const float *p) { o[1] = -quarter(p); }
