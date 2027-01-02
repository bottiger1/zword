// The low half of a `double`, stored as MOVSS stores a `float`, by functions
// whose callers leave the `double` in different ways, and, for MSVC, whole
// vectors that `__vectorcall` passes where the convention has a `float`. Built
// by build.sh into halves.dll and halves.pdb, and halves.so with its debug
// information.
#include <math.h>
#include <string.h>
#include <xmmintrin.h>
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default"), noipa))
#endif

struct Tank {
    int count;
    float level;
    double volume;
    float sides[4];
};

extern "C" volatile int steps;
volatile int steps;

static inline float low(double v) { return *(float *)&v; }

API double read_volume(Tank *t) { steps++; return t->volume * 3.0; }
API float read_level(Tank *t) { steps++; return t->level * 3.0f; }

// Each has callers of its own, so that no other caller speaks for it.
API void of_result(Tank *t, double v) { t->level = low(v); }
API void of_int(Tank *t, double v) { t->level = low(v); }
API void of_sign(Tank *t, double v) { t->level = low(v); }
API void of_choice(Tank *t, double v) { t->level = low(v); }
API void of_pointer(Tank *t, double v) { t->level = low(v); }
API void of_received(Tank *t, double v) { t->level = low(v); }
API void of_nobody(Tank *t, double v) { t->level = low(v); }
API int and_count(Tank *t, double v) { t->level = low(v); return t->count + 3; }
API void computed(Tank *t, double v) { t->level = low(v) * 2.0f; steps++; }

API void pass_result(Tank *t) { of_result(t, read_volume(t)); steps++; }
API void pass_int(Tank *t) { of_int(t, (double)t->count); steps++; }
API void pass_sign(Tank *t) { of_sign(t, fabs(t->volume)); steps++; }
API void pass_choice(Tank *t, int n) { of_choice(t, n ? 1.5 : 2.5); steps++; }
API void pass_pointer(Tank *t, double (*g)(Tank *)) { of_pointer(t, g(t)); steps++; }
API void pass_received(Tank *t, double v) { steps++; of_received(t + 1, v); steps++; }
API void pass_computed(Tank *t) { computed(t, read_volume(t)); steps++; }

// The half of a result of a call through a pointer, stored and handed on to a
// function that computes with it.
struct Source { double (*read)(Tank *); int id; };
API void keep_low(Tank *t, Source *s) { t->level = low(s->read(t)); steps++; }
API void compute_given(Tank *t, double v) { t->level = low(v) * 2.0f; steps++; }
API void pass_given(Tank *t, Source *s) { compute_given(t, s->read(t)); steps++; }
API void compute_received(Tank *t, double v) { t->level = low(v) * 2.0f; steps++; }
API void pass_through(Tank *t, double v) { steps++; compute_received(t, v); steps++; }

// A `float` each caller is known to leave.
API void set_level(Tank *t, float v) { t->level = v; }
API void level_loaded(Tank *t) { set_level(t, t->sides[1]); steps++; }
API void level_result(Tank *t) { set_level(t, read_level(t)); steps++; }
API void level_int(Tank *t) { set_level(t, (float)t->count); steps++; }
API void level_choice(Tank *t, int n) { set_level(t, n ? 1.5f : t->sides[n]); steps++; }

#ifdef _MSC_VER
API void __vectorcall set_sides(Tank *t, __m128 v) { _mm_storeu_ps(t->sides, v); }
API void __vectorcall both(Tank *t, __m128 v) {
    t->level = _mm_cvtss_f32(v) * 0.5f;
    set_sides(t, v);
    steps++;
}
API void __vectorcall first_kept(Tank *t, __m128 v) {
    _mm_store_ss(&t->level, v);
    steps++;
    set_sides(t + 1, v);
    steps++;
}
API void __vectorcall both_again(Tank *t, __m128 v) { steps++; both(t, v); }
API void __vectorcall through(Tank *t, __m128 v, void(__vectorcall *f)(Tank *, __m128)) {
    t->level = _mm_cvtss_f32(v) * 0.5f;
    steps++;
    f(t, v);
    steps++;
}
#endif
