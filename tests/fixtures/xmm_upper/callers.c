/* One loaded number negated in every lane of its register, for callers that
 * use the lanes above it in a way of their own, and for one that does not.
 * Built with cl 19.50, -O2. Every function has one caller. */
#include <emmintrin.h>
#define API __declspec(dllexport)
#define ALONE __declspec(noinline)
extern void _ReadWriteBarrier(void);
#pragma intrinsic(_ReadWriteBarrier)

int _fltused;
int calls;

struct Row {
    float a, b, c, d;
    double e;
    int count;
};

#define NEGATED(number, name, member)                                         \
    static ALONE __m128 name(const struct Row *row) {                         \
        _ReadWriteBarrier();                                                  \
        calls += number;                                                      \
        return _mm_xor_ps(_mm_load_ss(&row->member), _mm_set1_ps(-0.0f));     \
    }
NEGATED(1, kept, a)
NEGATED(2, lowered, b)
NEGATED(3, handed, c)
static ALONE __m128d kept_double(const struct Row *row) {
    _ReadWriteBarrier();
    calls += 4;
    return _mm_xor_pd(_mm_load_sd(&row->e), _mm_set1_pd(-0.0));
}
static ALONE float number(const struct Row *row) {
    _ReadWriteBarrier();
    calls += 5;
    return -row->d;
}

static ALONE void count(struct Row *row, int by) {
    _ReadWriteBarrier();
    row->count += by;
}

/* cl sees that `count` leaves XMM0 alone and keeps the vector there. */
API int over_call(struct Row *row, int by) {
    __m128 v = kept(row);
    count(row, by);
    return _mm_movemask_ps(v);
}
API int over_call_double(struct Row *row, int by) {
    __m128d v = kept_double(row);
    count(row, by);
    return _mm_movemask_pd(v);
}
/* The result is the third lane. */
API float lane(const struct Row *row) {
    __m128 v = lowered(row);
    return _mm_cvtss_f32(_mm_shuffle_ps(v, v, 0xaa));
}
/* A function between the vector and the code that reads it. */
static ALONE __m128 between(const struct Row *row) {
    __m128 v = handed(row);
    calls += 6;
    return v;
}
API int wrapped(const struct Row *row) { return _mm_movemask_ps(between(row)); }

/* The low lane alone, and another number in XMM0 before the end. */
API float scalar(const struct Row *row, float *to) {
    *to = number(row);
    return row->a;
}
