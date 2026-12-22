// Structures returned in memory and passed by reference, and elements of a
// `float *` and an `int *`: the functions the test
// `a_prototype_declares_what_the_text_names` reads.
#include <stdint.h>
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define MEMBER __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default"), noinline, noclone))
#define MEMBER __attribute__((visibility("default"), noinline, noclone))
#endif

union Words { uint8_t b[16]; uint16_t h[8]; uint32_t w[4]; };
struct Arg { union Words u; };
struct Res { uint32_t x, y, z, t; };
struct Big { uint32_t x[8]; float f; };
// By reference under System V too: it has a copy constructor.
struct Kept { uint32_t a[4]; Kept(); Kept(const Kept &); ~Kept(); };
struct Vec { float x, y, z; MEMBER Vec add(Vec o) const; MEMBER Vec scaled(float k) const; };

MEMBER Vec Vec::add(Vec o) const { Vec r; r.x = x + o.x; r.y = y + o.y; r.z = z + o.z; return r; }
MEMBER Vec Vec::scaled(float k) const { Vec r; r.x = x * k; r.y = y * k; r.z = z * k; return r; }

API Res wordat(Arg a, int k) { Res r = {0, 0, 0, 0}; r.y = a.u.w[k & 3]; return r; }
API Res halfat(Arg a, int k) { Res r = {0, 0, 0, 0}; r.y = a.u.h[k & 3]; return r; }
API Res byteat(Arg a, int k) { Res r = {0, 0, 0, 0}; r.y = a.u.b[k & 3]; return r; }
API Big kept(Kept v, int k) { Big b = {}; b.x[1] = v.a[k & 3]; return b; }
API int plain(Kept v, int k) { return v.a[k & 3]; }
// A structure returned in memory and only pointers and scalars passed.
API Res made(const Arg *a, uint32_t k) { Res r; r.x = a->u.w[0]; r.y = k; r.z = 1; r.t = 2; return r; }

API void fill(float *p, const Vec *v, int64_t i) { p[i] = v->y; }
API void turn(float *p, int64_t i, int64_t j) { p[i] = p[j]; }
API uint32_t bits(float *p, int64_t i) { return ((uint32_t *)p)[i]; }
API int below(int *p, int64_t i) { return (uint32_t)p[i] < 5; }
API int64_t wide(int *p, int64_t i) { return p[i]; }
