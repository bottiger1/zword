/* Conversions that round as MXCSR says, before and after it changes, and
 * float parameters read by instructions that work on the whole register. */
#include <immintrin.h>
#ifdef _MSC_VER
int _fltused;
#define X __declspec(dllexport)
#define N __declspec(dllexport) __declspec(noinline)
#else
#define X __attribute__((visibility("default")))
#define N __attribute__((visibility("default"), noinline, noipa))
#endif
#define CV(x) _mm_cvtss_si32(_mm_set_ss(x))
#define CD(x) _mm_cvtsd_si32(_mm_set_sd(x))
enum { NEAREST = 0x1f80, UPWARD = 0x5f80 };

/* What fesetround does. */
N void set_mode(unsigned mode) { _mm_setcsr(mode); }

/* Rounded before the mode changes, after it, and before a call that is not
 * always made. */
X int round_then_set(float x) { int r = CV(x); set_mode(UPWARD); return r + 1; }
X int round_up(float x) { set_mode(UPWARD); int r = CV(x); set_mode(NEAREST); return r + 1; }
X int round_maybe(double x, int k) { int r = CD(x); if (k) set_mode(UPWARD); return r - k; }
X int round_load(const float *p) { int r = CV(p[3]); set_mode(UPWARD); return r + 1; }
/* The same number under both modes. */
X int round_twice(float x) { int r = CV(x); set_mode(UPWARD); r = r * 16 + CV(x); set_mode(NEAREST); return r; }
/* The mode is set in place. */
X int round_inline(float x) { int r = CV(x); _mm_setcsr(UPWARD); return r + 1; }

/* The parameters are numbers, whatever reads them. */
X int float_param(float x) { return CV(x); }
X int double_param(int k, double x) { return CD(x) + k; }
X float float_twice(float x) { return x - (float)CV(x); }
X int truncated(float x) { return (int)x; }
X int float_sum(float x) { return CV(x + x); }
X void spread(float *o, float x) { _mm_storeu_ps(o, _mm_set1_ps(x)); }
X void spread_d(double *o, double x) { _mm_storeu_pd(o, _mm_set1_pd(x)); }
X int shifted(float x) { return _mm_cvtsi128_si32(_mm_slli_epi32(_mm_castps_si128(_mm_set_ss(x)), 1)); }
X void signs(int *o, float x) { _mm_storeu_si128((__m128i *)o, _mm_srai_epi32(_mm_castps_si128(_mm_set1_ps(x)), 31)); }
X void quads(long long *o, double x) { _mm_storeu_si128((__m128i *)o, _mm_slli_epi64(_mm_castpd_si128(_mm_set1_pd(x)), 1)); }
