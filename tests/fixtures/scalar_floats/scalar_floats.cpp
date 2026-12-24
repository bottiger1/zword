/* Scalar floating-point code that compilers write with registers and slots an
   ordinary expression does not show, and code that looks like it but is not.
   Built by GCC 13 and MSVC cl at -O2 (build.sh). */
#include <stdint.h>
#include <string.h>
#include <emmintrin.h>
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define INNER static __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#define INNER static __attribute__((noinline))
#endif

struct Ray {
    float half[3], center[3];
};
struct Box {
    float low[4], high[4];
};
typedef void (*use_fn)(Ray *);
typedef void (*set_fn)(float *);

/* Loaded, computed with and stored; the callee is not known. */
API void half_size(Ray *out, const float *a, const float *b, use_fn use) {
    out->half[0] = (b[0] - a[0]) * 0.5f;
    out->half[1] = (b[1] - a[1]) * 0.5f;
    out->half[2] = (b[2] - a[2]) * 0.5f;
    out->center[0] = -out->half[0];
    out->center[1] = -out->half[1];
    out->center[2] = -out->half[2];
    use(out);
}

/* The limits are read back from slots, as MSVC's older std::max and std::min
   do with the temporaries their references need. */
API float clamp_slots(float x, float y) {
    volatile float low = 0.0f, high = 1.0f;
    float r = x * y + 1.5f, limit = low;
    r = r > limit ? r : limit;
    limit = high;
    return r < limit ? r : limit;
}

/* The slot of the limit holds a result later, which the callee changes. */
API float handed_later(set_fn set, float x) {
    volatile float slot = 0.0f;
    float limit = slot, r = x * 10.0f;
    slot = r;
    r = r > limit ? r : limit;
    set((float *)&slot);
    return r * slot;
}

/* The callee changes the constant. */
API float changed_constant(set_fn set, float x) {
    float limit = 2.0f;
    set(&limit);
    return x * limit;
}

/* Another path stores another constant. */
API float one_of_two(int which, float x) {
    volatile float scale = 2.0f;
    if (which) scale = 3.0f;
    return x * scale;
}

/* The rounding conversion before a switch: the status flags it sets reach the
   table jump and nothing reads them. */
API int rounded_case(float x, int which) {
    int n = _mm_cvtss_si32(_mm_set_ss(x - 0.5f));
    float back = (float)n;
    switch (which) {
    case 0: return n + 11;
    case 1: return n * 7;
    case 2: return back < x ? 5 : n;
    case 3: return n ^ 0x55;
    case 4: return n - 1000;
    case 5: return back > x ? n : 9;
    case 6: return n / 3;
    default: return 0;
    }
}

/* Four floats copied at once and computed with one by one. */
API float copy_and_square(float *out, const float *in) {
    __m128 v = _mm_loadu_ps(in);
    _mm_storeu_ps(out, v);
    __m128 s = _mm_mul_ps(v, v);
    float x = _mm_cvtss_f32(s), y = _mm_cvtss_f32(_mm_shuffle_ps(s, s, 1)),
          z = _mm_cvtss_f32(_mm_shuffle_ps(s, s, 2));
    return x + y + z;
}

/* Four floats that are only copied. */
API void copy_only(float *out, const float *in) { _mm_storeu_ps(out, _mm_loadu_ps(in)); }

/* A comparison of three lanes, each tested. */
API int overlap(const Box *a, const Box *b) {
    __m128 out = _mm_or_ps(_mm_cmplt_ps(_mm_loadu_ps(a->high), _mm_loadu_ps(b->low)),
                           _mm_cmplt_ps(_mm_loadu_ps(b->high), _mm_loadu_ps(a->low)));
    const __m128i m = _mm_castps_si128(out);
    int x = _mm_cvtsi128_si32(m), y = _mm_cvtsi128_si32(_mm_srli_si128(m, 4)),
        z = _mm_cvtsi128_si32(_mm_srli_si128(m, 8));
    return (x | y | z) == 0;
}

/* Masks that choose lanes: vector code. */
API void smaller(float *out, const float *a, const float *b, int n) {
    for (int i = 0; i < n; i += 4) {
        __m128 x = _mm_loadu_ps(a + i), y = _mm_loadu_ps(b + i), m = _mm_cmplt_ps(x, y);
        _mm_storeu_ps(out + i, _mm_or_ps(_mm_and_ps(m, _mm_mul_ps(x, x)), _mm_andnot_ps(m, y)));
    }
}

static
#ifdef _MSC_VER
__declspec(noinline)
#else
__attribute__((noinline))
#endif
void add_half(float *p, float v) {
    *p = *p * 0.5f + v;
}

/* Where the callee is called, the product takes what it leaves in the slot: a
   number, also where the text reads the slot in the product. The mask that
   was tested is still in a register at that call: no argument. */
API int test_then_call(float *a, float x, int which, int n) {
    a[9] = a[1];
    __m128 p = _mm_loadu_ps(a + 8), q = _mm_loadu_ps(a + 1);
    __m128i m = _mm_castps_si128(_mm_or_ps(_mm_cmple_ps(p, q), _mm_cmpord_ps(q, _mm_add_ps(p, p))));
    if ((_mm_cvtsi128_si32(m) | _mm_cvtsi128_si32(_mm_srli_si128(m, 4))) != 0)
        n += 4;
    float scale = -1.0f;
    if (which & 2)
        add_half(&scale, x + x);
    float y = scale * a[9];
    return n + (y > a[9]);
}

static
#ifdef _MSC_VER
__declspec(noinline)
#else
__attribute__((noinline))
#endif
float other_root(float v) {
    return v * -0.25f + 3.0f;
}

/* Four floats copied at once; at the call the registers of the square sum
   still hold the rest of them. */
API float copy_and_length(float *out, const float *in) {
    __m128 v = _mm_loadu_ps(in);
    _mm_storeu_ps(out, v);
    __m128 y = _mm_shuffle_ps(v, v, 0x55), z = _mm_shuffle_ps(v, v, 0xaa);
    __m128 d = _mm_add_ss(_mm_add_ss(_mm_mul_ss(v, v), _mm_mul_ss(y, y)), _mm_mul_ss(z, z));
    float sum = _mm_cvtss_f32(d);
    float r = 0.0f > sum ? other_root(sum) : sum;
    return r + _mm_cvtss_f32(y);
}

struct Block {
    int count;
    float low[4], high[4];
    int mark;
};

/* A lane and its negative meet in a register that a comparison reads. */
API int mirrored_lane(Block *b, int k) {
    __m128 v = _mm_add_ps(_mm_loadu_ps(b->low), _mm_loadu_ps(b->high));
    _mm_storeu_ps(b->low, v);
    __m128 w = _mm_xor_ps(v, _mm_set1_ps(-0.0f));
    _mm_storeu_ps(b->high, w);
    if (k > 0) b->mark = k;
    if (k == 0) {
        b->count ^= 5;
        v = w;
    }
    float left = _mm_cvtss_f32(_mm_shuffle_ps(v, v, 0x55));
    return k + (left > _mm_cvtss_f32(_mm_shuffle_ps(w, w, 0xff)));
}

static inline int bits_of(float x) {
    union {
        float f;
        int i;
    } u;
    u.f = x;
    return u.i;
}

/* The bits of a product, in the register the other results are made in. */
API int bits_of_a_product(Block *b, float x, float y, int which) {
    float sum = y + 0.0f;
    b->count = b->mark;
    volatile float scale = 1e-42f;
    ((volatile unsigned short *)&scale)[0] += (unsigned short)bits_of(x);
    float product = scale * (b->low[2] + y);
    b->high[3] = b->low[2] + 1.0f;
    switch (which) {
    case 0: return b->mark + 0;
    case 2: return sum > y + 1.0f;
    case 3: return bits_of(b->low[2]);
    case 5: return bits_of(product);
    }
    return which;
}

/* A constant is one of the results; the last leaves three more lanes in XMM0. */
API float constant_or_lane(Block *b, int which) {
    __m128 v = _mm_loadu_ps(b->high);
    _mm_storeu_ps(b->low, v);
    float lane = _mm_cvtss_f32(_mm_shuffle_ps(v, v, 0xaa));
    if (which == 1) return 5.0f;
    if (which == 2) return (float)(b->count + 39);
    if (which == 3) return (float)(b->count * 7);
    return lane - b->low[1];
}

/* The lane handed to the callee is the result as well. */
API float lane_handed_on(float *a, float x) {
    __m128 v = _mm_mul_ps(_mm_loadu_ps(a), _mm_loadu_ps(a + 4));
    _mm_storeu_ps(a, v);
    v = _mm_sub_ps(_mm_mul_ps(v, v), v);
    float lane = _mm_cvtss_f32(_mm_movehl_ps(v, v));
    a[9] = other_root(lane) + x;
    return lane;
}

/* Under the Microsoft convention the arguments from the fifth on are on the
   stack, and the callee reads these as numbers. */
INNER float weighted(float a, float b, float c, float d, float e, float f, float g) {
    return a * b + c * d + e * f - g;
}

API float numbers_on_the_stack(const float *p) {
    return weighted(p[1], p[2], p[3], p[4], p[0] * p[5], p[6] + p[0], p[0] - p[7]) + 1.0f;
}

/* The fifth argument is an integer: the bits of a number. */
INNER int mixed(float a, float b, float c, float d, int e) {
    return (int)(a * b + c * d) ^ e;
}

API int bits_on_the_stack(const float *p) {
    return mixed(p[1], p[2], p[3], p[4], bits_of(p[0] * p[5])) + 1;
}

/* The number is made in a register whose other lanes are made with it. */
API int step_up_scaled(const float *p) {
    __m128d v = _mm_cvtps_pd(_mm_mul_ss(_mm_set_ss(p[0]), _mm_set_ss(p[1])));
    int64_t n = _mm_cvttsd_si64(v);
    if (n != INT64_MIN && (double)n != _mm_cvtsd_f64(v))
        v = _mm_set_sd((double)(n + ((_mm_movemask_pd(_mm_unpacklo_pd(v, v)) & 1) ^ 1)));
    return _mm_cvttsd_si32(v);
}

/* An unsigned 64-bit integer has no conversion instruction. */
API float unsigned_to_float(uint64_t x) { return (float)x; }
API void unsigned_to_double(double *out, const uint64_t *x) { *out = (double)*x * 0.5; }

/* What a ceiling is without SSE4.1: one more than the integer unless the
   number is negative. The sign is taken from a pair of lanes. */
API double step_up(double x) {
    __m128d v = _mm_set_sd(x);
    int64_t n = _mm_cvttsd_si64(v);
    if (n == INT64_MIN || (double)n == x) return x;
    return (double)(n + ((_mm_movemask_pd(_mm_unpacklo_pd(v, v)) & 1) ^ 1));
}

struct Point {
    float x, y, z;
};

/* The first two numbers are loaded and copied as 64 bits. */
API void length_of_copy(const Point *p, Point *kept, float *out) {
    Point v = *p;
    *kept = v;
    *out = v.x * v.x + v.y * v.y + v.z * v.z;
}

/* So are these, and nothing computes with them. */
API void copy_pair(const Point *p, Point *kept) {
    memcpy(kept, p, 8);
}

/* The bits of a number as a signed integer. */
API int below_zero(float *out, float a, float b) {
    float v = a - b;
    out[0] = v;
    return bits_of(v) < 0 ? 7 : 1;
}
API int sign_spread(float *out, float a, float b, int k) {
    float v = a - b;
    out[0] = v;
    return (bits_of(v) >> 31) & k;
}
API int bits_below(float a, float b, int limit) {
    int bits = bits_of(a * b);
    if (bits < limit) return limit;
    return bits >> 31;
}

/* The pair whose sign is taken stays in XMM0 over the call: the result is
   the integer. */
INNER int stepped(int k) { return k * 3 + 1; }
API int sign_counted(int *out, const float *p) {
    __m128d v = _mm_set1_pd((double)(p[0] - 2.0f));
    int r = stepped((_mm_movemask_pd(v) >> 1) & 1);
    out[0] = r;
    return r;
}
