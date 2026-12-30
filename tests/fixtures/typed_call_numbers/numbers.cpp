// Numbers calls return in XMM0, stored and handed on.
#include <xmmintrin.h>
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif

extern "C" int _fltused;
int _fltused;

struct Vec { float x, y, z; };
struct Body { int id; Vec place; float size; double mass; int count; float four[4]; };
struct Maker { virtual float make(int kind); virtual int count(); };
volatile float g_seed;
volatile int g_calls;

NI float roll(float from, float to) { g_seed = g_seed + 1; return from + g_seed * (to - from); }
NI double weigh(int id) { g_calls = g_calls + 1; return g_calls * 0.25 + id; }
NI int whole(float value) { g_calls = g_calls + 1; return (int)(value * 2) + g_calls; }
NI void send(Body *body, double mass) { g_calls = g_calls + 1; body->mass = mass * g_calls; }
NI void fifth(int a, int b, int c, int d, float value) { g_calls = g_calls + a + b + c + d; g_seed = value; }
NI __m128 four(float value) { return _mm_add_ps(_mm_set1_ps(value), _mm_set1_ps(g_seed)); }
float Maker::make(int kind) { return g_seed * kind; }
int Maker::count() { return g_calls; }
EX Maker *maker() { static Maker made; return &made; }

EX void stored(Body *body) { body->size = roll(1, 2); }
EX void stored_thrice(Body *body) {
    body->place.x = roll(1, 2); body->place.y = roll(3, 4); body->place.z = roll(5, 6);
}
EX void stored_double(Body *body) { body->mass = weigh(3); }
EX int handed_on(int scale) { return whole(roll(1, 2)) * scale; }
EX void handed_double(Body *body) { send(body, weigh(3)); }
EX void through_a_pointer(Body *body, float (*make)(int)) { body->size = make(3); }
EX void of_a_member(Body *body, Maker *maker) { body->size = maker->make(4); }
// The bits are compared and stored.
EX void changed(Body *body) {
    float value = roll(1, 2);
    if (*(int *)&body->size != *(int *)&value) { g_calls = g_calls + 1; body->size = value; }
}
// The fifth argument is on the stack.
EX void on_the_stack(Body *body) { float value = roll(1, 2); fifth(1, 2, 3, 4, value); body->size = value; }
// The bits are read alone.
EX void bits_alone(Body *body) { float value = roll(1, 2); body->count = *(int *)&value; }
// All of the register is read.
EX void all_four(Body *body) { _mm_storeu_ps(body->four, four(3)); }
// The low lane of a vector a function returns.
EX void one_of_four(Body *body) { body->size = _mm_cvtss_f32(four(3)); }
