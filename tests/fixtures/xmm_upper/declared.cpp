// Functions whose exported names carry the type of their result, each with a
// caller whose use of the lanes above the low one the code leaves open: it
// hands the result to a function through a pointer.
// Built with cl 19.50, -O2.
#include <emmintrin.h>
#define API __declspec(dllexport)
#define ALONE __declspec(noinline)

extern "C" int _fltused;
int _fltused;
int calls;

struct Row {
    float a, b;
    double c;
    int count;
    int counts[4];
};

// The sign of one loaded number changed.
API ALONE float minus(const Row *row) {
    calls += 1;
    return -row->a;
}
API ALONE double minus_double(const Row *row) {
    calls += 2;
    return -row->c;
}
// The same code for a vector.
API ALONE __m128 minus_lanes(const Row *row) {
    calls += 3;
    return _mm_xor_ps(_mm_load_ss(&row->b), _mm_set1_ps(-0.0f));
}
// One number converted with the packed instruction, and four.
API ALONE float converted(const Row *row) {
    calls += 4;
    return (float)row->count;
}
API ALONE __m128 converted_lanes(const Row *row) {
    calls += 5;
    return _mm_cvtepi32_ps(_mm_loadu_si128((const __m128i *)row->counts));
}

extern "C" API float use_minus(const Row *row, float (*next)(float)) {
    return next(minus(row));
}
extern "C" API double use_minus_double(const Row *row, double (*next)(double)) {
    return next(minus_double(row));
}
extern "C" API float use_converted(const Row *row, float (*next)(float)) {
    return next(converted(row));
}
