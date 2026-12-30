// The first 4 or 8 bytes of what a call returns in XMM0, for each kind of
// result and of call.
#include <string.h>
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif

extern "C" int _fltused;
int _fltused;

struct Pair { float x, y; };
union Halves { double whole; float low[2]; };
struct Body;
struct Maker {
    virtual float make_one(int k); virtual double make_long(int k); virtual Pair make_two(int k);
};
// Two classes: which function runs, the compiler does not guess.
struct Shop { virtual float sell_one(int k); virtual double sell_long(int k); virtual Pair sell_two(int k); };
struct Stall : Shop { float sell_one(int k); double sell_long(int k); Pair sell_two(int k); };
struct Calls { float (*call_one)(Body *, int); double (*call_long)(Body *, int); Pair (*call_two)(Body *, int); };
struct Body { float part; float rest; double mass; Pair pair; Maker *maker; Calls *calls; Shop *shop; void *raw;
    float (*spare_one)(Body *, int); double (*spare_long)(Body *, int); };
volatile int g_calls;
// The C runtime's, which has no types: in runtime.cpp for the DLL, in no
// library the shared object names.
extern "C" double sin(double); extern "C" float sinf(float);
#ifdef _MSC_VER
#pragma function(sin, sinf)
#endif

NI float one(Body *body, int k) { g_calls = g_calls + k; return body->rest; }
NI double wide(Body *body, int k) { g_calls = g_calls + k; return body->mass; }
NI Pair two(Body *body, int k) { g_calls = g_calls + k; return body->pair; }
float Maker::make_one(int k) { g_calls = g_calls + k; return (float)k; }
double Maker::make_long(int k) { g_calls = g_calls + k; return k; }
Pair Maker::make_two(int k) { g_calls = g_calls + k; Pair pair = {(float)k, 1}; return pair; }
float Shop::sell_one(int k) { return (float)(k + g_calls); }
double Shop::sell_long(int k) { return k + g_calls; }
Pair Shop::sell_two(int k) { Pair pair = {1, (float)(k + g_calls)}; return pair; }
float Stall::sell_one(int k) { return (float)(k - g_calls); }
double Stall::sell_long(int k) { return k - g_calls; }
Pair Stall::sell_two(int k) { Pair pair = {2, (float)(k - g_calls)}; return pair; }
EX Shop *shop(int k) { static Shop plain; static Stall small; return k ? &plain : &small; }
EX Maker *maker() { static Maker made; return &made; }

#define LOW(value) memcpy(&body->part, &value, 4)
#define ALL(value) memcpy(&body->mass, &value, 8)
EX int direct_float_4(Body *body, int k) { float value = one(body, k); LOW(value); return k; }
EX int direct_double_4(Body *body, int k) { double value = wide(body, k); LOW(value); return k; }
EX int direct_double_8(Body *body, int k) { double value = wide(body, k); ALL(value); return k; }
EX int direct_pair_4(Body *body, int k) { Pair value = two(body, k); LOW(value); return k; }
EX int direct_pair_8(Body *body, int k) { Pair value = two(body, k); ALL(value); return k; }
EX int pointer_float_4(Body *body, int k) { float value = body->calls->call_one(body, k); LOW(value); return k; }
EX int pointer_double_4(Body *body, int k) { double value = body->calls->call_long(body, k); LOW(value); return k; }
EX int pointer_double_8(Body *body, int k) { double value = body->calls->call_long(body, k); ALL(value); return k; }
EX int pointer_pair_4(Body *body, int k) { Pair value = body->calls->call_two(body, k); LOW(value); return k; }
EX int pointer_pair_8(Body *body, int k) { Pair value = body->calls->call_two(body, k); ALL(value); return k; }
EX int virtual_float_4(Body *body, int k) { float value = body->maker->make_one(k); LOW(value); return k; }
EX int virtual_double_4(Body *body, int k) { double value = body->maker->make_long(k); LOW(value); return k; }
EX int virtual_double_8(Body *body, int k) { double value = body->maker->make_long(k); ALL(value); return k; }
EX int virtual_pair_4(Body *body, int k) { Pair value = body->maker->make_two(k); LOW(value); return k; }
EX int virtual_pair_8(Body *body, int k) { Pair value = body->maker->make_two(k); ALL(value); return k; }
EX int table_float_4(Body *body, int k) { float value = body->shop->sell_one(k); LOW(value); return k; }
EX int table_double_4(Body *body, int k) { double value = body->shop->sell_long(k); LOW(value); return k; }
EX int table_double_8(Body *body, int k) { double value = body->shop->sell_long(k); ALL(value); return k; }
EX int table_pair_4(Body *body, int k) { Pair value = body->shop->sell_two(k); LOW(value); return k; }
EX int table_pair_8(Body *body, int k) { Pair value = body->shop->sell_two(k); ALL(value); return k; }
// Of two callees, one has a name: `(*v1)(body, k)`, or `(*wide)(body, k)`.
EX int chosen_float_4(Body *body, int k) { float value = (k & 8 ? body->calls->call_one : one)(body, k); LOW(value); return k; }
EX int chosen_double_4(Body *body, int k) { double value = (k & 8 ? body->calls->call_long : wide)(body, k); LOW(value); return k; }
EX int named_float_4(Body *body, int k) { float value = (k & 8 ? body->spare_one : one)(body, k); LOW(value); return k; }
EX int named_double_4(Body *body, int k) { Halves value; value.whole = (k & 8 ? body->spare_long : wide)(body, k); body->part = value.low[0]; return k; }
EX int library_float_4(Body *body, int k) { float value = sinf(body->rest); LOW(value); return k; }
EX int library_double_4(Body *body, int k) { double value = sin(body->mass); LOW(value); return k; }
EX int library_double_8(Body *body, int k) { double value = sin(body->mass); ALL(value); return k; }
// A pointer to nothing in particular, once with a name.
EX int raw_double_4(Body *body, int k) { double value = ((double (*)(Body *, int))body->raw)(body, k); LOW(value); return k; }
EX int address_float_4(Body *body, long long *table) { float value = ((float (*)(Body *, int))table[3])(body, 1); LOW(value); return 0; }
