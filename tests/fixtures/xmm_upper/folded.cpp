// Equal functions, of which the linker keeps one body: the name that is left
// is that of the exported one. Built with cl 19.50, -O2.
#include <emmintrin.h>
#define API __declspec(dllexport)
#define ALONE __declspec(noinline)

extern "C" int _fltused;
int _fltused;

struct Row {
    float a, b;
    int counts[4];
    double c;
};

// A number, and the vector its body also makes, whose signs are all read.
API ALONE float minus(const Row *row) { return -row->a; }
static ALONE __m128 minus_lanes(const Row *row) {
    return _mm_xor_ps(_mm_load_ss(&row->a), _mm_set1_ps(-0.0f));
}
extern "C" API int signs(const Row *row) { return _mm_movemask_ps(minus_lanes(row)); }
API ALONE double minus_double(const Row *row) { return -row->c; }
static ALONE __m128d minus_lanes_double(const Row *row) {
    return _mm_xor_pd(_mm_load_sd(&row->c), _mm_set1_pd(-0.0));
}
extern "C" API void store_lanes(const Row *row, double *to) {
    _mm_storeu_pd(to, minus_lanes_double(row));
}
// The number alone, whose caller reads no more of it.
API ALONE float minus_second(const Row *row) { return -row->b; }
extern "C" API float more(const Row *row) { return minus_second(row) + 1.0f; }

// A vector by a name of the convention that hands vectors on in registers.
API ALONE __m128 __vectorcall minus_fast(const Row *row) {
    return _mm_xor_ps(_mm_load_ss((const float *)&row->counts[2]), _mm_set1_ps(-0.0f));
}
