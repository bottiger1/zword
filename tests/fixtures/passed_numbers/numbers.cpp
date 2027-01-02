// Numbers that a function only stores, hands on or takes from a call, beside
// vectors and structures of two floats that travel in the same registers.
// Built by build.sh into numbers.dll and numbers.so.
#include <xmmintrin.h>
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default"), noipa))
#endif

struct Pair { float x, y; };
struct Box {
    int count;
    float width;
    double depth;
    float sides[4];
    Pair corner;
    float (*measure)(float);
};

extern "C" volatile int steps;
volatile int steps;

API void set_width(Box *b, float w) { b->width = w; }
API void set_depth(Box *b, double d) { b->depth = d; }
API void scale_width(Box *b, float w) { b->width = w * 3.0f; steps++; }
API void scale_depth(Box *b, double d) { b->depth = d * 3.0; steps++; }
API float half(float v) { return v * 0.5f + 1.0f; }

API void hand_on(Box *b, float w) { steps++; set_width(b + 1, w); scale_width(b, w); }
API void hand_on_twice(Box *b, float w) { steps++; hand_on(b, w); steps++; }
API void hand_on_depth(Box *b, double d) { steps++; scale_depth(b, d); }
API void zeros(Box *b) { scale_width(b, 0.0f); scale_depth(b, 0.0); set_width(b + 2, 0.0f); }
API void result_handed_on(Box *b) { scale_width(b, half(b->sides[1])); steps++; }
API void result_stored(Box *b) { b->width = b->measure(b->sides[2]); }
API void down(Box *b, int n, float w) {
    if (n > 0) { down(b + 1, n - 1, w); steps++; down(b, n - 2, w); } else b->width = w;
}
// Nothing says what the number is.
API void nothing_known(Box *b, int n, float w) {
    if (n > 0) { nothing_known(b + 1, n - 1, w); steps++; nothing_known(b, n - 2, w); }
}

API void set_corner(Box *b, Pair p) { b->corner = p; }
API void hand_corner_on(Box *b, Pair p) { steps++; set_corner(b, p); }
API void no_corner(Box *b) { Pair p = {0.0f, 0.0f}; set_corner(b, p); }

API void set_sides(Box *b, __m128 v) { _mm_storeu_ps(b->sides, v); }
API void first_side(Box *b, __m128 v) { b->width = _mm_cvtss_f32(v) * 2.0f; }
API void hand_sides_on(Box *b, __m128 v) { steps++; first_side(b, v); set_sides(b, v); }
API void either_side(Box *b, __m128 v) { steps++; if (b->count) set_sides(b, v); else first_side(b, v); }
API __m128 seen(Box *b, __m128 v) { if (_mm_cvtss_f32(v) > 1.0f) b->count = 1; return v; }
API __m128 seen_twice(Box *b, __m128 v) { if (_mm_cvtss_f32(v) > 2.0f) b->count = 2; return seen(b, v); }
API void both_halves(Box *b, __m128 v) { _mm_storeu_ps(b->sides, seen(b, v)); }

// The low half of a `double`, stored as MOVSS stores a `float`.
union Halves { double whole; float low; };
API void set_low_half(Box *b, double d) { Halves h; h.whole = d; b->width = h.low; }
API void hand_half_on(Box *b, double d) { steps++; set_low_half(b, d * 2.0); }
API void hand_half_on_again(Box *b, double d) { b->depth = d; steps++; set_low_half(b, d); }
