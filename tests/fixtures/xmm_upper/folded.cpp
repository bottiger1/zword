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
    float d, e, f;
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

// Callers that read the lanes later: after a call that leaves the register
// alone, one of them as their own number, and through a function that hands
// the vector on.
extern "C" void _ReadWriteBarrier(void);
#pragma intrinsic(_ReadWriteBarrier)
int used;
static ALONE void use(int more) {
    _ReadWriteBarrier();
    used += more;
}
#define PAIR(kind, member)                                                                         \
    API ALONE float minus_##kind(const Row *row) { return -row->member; }                          \
    static ALONE __m128 lanes_##kind(const Row *row) {                                             \
        return _mm_xor_ps(_mm_load_ss(&row->member), _mm_set1_ps(-0.0f));                          \
    }
PAIR(held, d)
PAIR(moved, e)
PAIR(handed, f)
extern "C" API int signs_held(const Row *row, int more) {
    __m128 lanes = lanes_held(row);
    use(more);
    return _mm_movemask_ps(lanes);
}
extern "C" API float third(const Row *row) {
    __m128 lanes = lanes_moved(row);
    return _mm_cvtss_f32(_mm_shuffle_ps(lanes, lanes, 0xaa));
}
static ALONE __m128 between(const Row *row) {
    __m128 lanes = lanes_handed(row);
    used += 2;
    return lanes;
}
extern "C" API int signs_handed(const Row *row) { return _mm_movemask_ps(between(row)); }
