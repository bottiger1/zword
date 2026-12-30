// Functions that return the low lane of a comparison mask: g++ 13 leaves the
// bits of another number in EAX on the way, which is no result. In `doubled`
// they are those of the result.
#include <emmintrin.h>
#define API extern "C" __attribute__((visibility("default")))

struct Marks {
    float in[8];
    float out[4];
    unsigned sum;
};

API float below(Marks *p, float x) {
    __m128 v = _mm_setr_ps(p->in[3], p->in[3] * x, p->in[6] * x, p->in[5]);
    v = _mm_cmplt_ss(v, _mm_set_ss(p->in[3]));
    _mm_storeu_ps(p->out, v);
    return _mm_cvtss_f32(v);
}

API float below_moved(Marks *p, float x) {
    __m128 v = _mm_setr_ps(p->in[3], p->in[3] * x, p->in[6] * x, p->in[5]);
    v = _mm_move_ss(_mm_loadu_ps(p->in), _mm_cmplt_ss(v, _mm_set_ss(p->in[3])));
    _mm_storeu_ps(p->out, v);
    return _mm_cvtss_f32(v);
}

API float doubled(Marks *p) {
    float twice = p->in[6] + p->in[6];
    unsigned bits;
    __builtin_memcpy(&bits, &twice, 4);
    p->sum += bits;
    p->in[2] = twice - twice;
    return twice;
}
