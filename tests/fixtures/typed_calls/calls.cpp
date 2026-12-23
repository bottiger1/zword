// What a callee's prototype says of a call: how many arguments it takes and
// of which types, whether it gives a result, and the objects whose addresses
// it receives. See README.md.
#include <stdint.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define NOINLINE __attribute__((noipa))
#endif
#define API extern "C" NOINLINE

enum Gait { STAND = 0, WALK = 1, RUN = 2, LEAP = 3 };
struct Vec { float x, y, z; Vec() {} Vec(float a, float b, float c); };
struct Hit { int state; Vec where; Gait gait; void *what; };
struct Rider { int64_t id; Gait gait; bool tired; Vec at; };
struct Lock { int64_t key; Rider *held; Lock(Rider *r); void open(); };

int64_t log_[8];
volatile int seen_;
NOINLINE Vec::Vec(float a, float b, float c) { x = a; y = b; z = c; }
NOINLINE Lock::Lock(Rider *r) { key = r->id; held = r; }
NOINLINE void Lock::open() { log_[1] = key; held = 0; }

API void rest(Rider *r, bool deep) { if (deep) r->id = 0; seen_ = 1; }
API void set_gait(Rider *r, Gait g) { r->gait = g; seen_ = g; }
API int weight(Rider *r, Gait g) { return (int)r->id * 4 + g; }
API void line(const Vec &from, const Vec &to) { log_[2] = (int64_t)from.x; log_[3] = (int64_t)to.z; }
API bool trace(Rider *r, Hit *hit) { hit->state = (int)r->id; hit->gait = RUN; return r->tired; }
API int64_t taken(int64_t &&v) { int64_t was = v; v = 0; return was; }

// a: bool and enum arguments.
API int tire(Rider *r) { rest(r, true); return r->tired; }
API int wake(Rider *r) { rest(r, false); return r->tired; }
API int same_gait(Rider *r) { return weight(r, r->gait) + 1; }
// b: calls that give no result, in a function that gives none.
API void stop(Rider *r) { set_gait(r, STAND); r->id = 1; rest(r, true); r->tired = false; }
// c: enums chosen, switched on, stored and compared.
API Gait next_gait(Rider *r, bool fast) { return fast ? LEAP : r->tired ? WALK : RUN; }
API int by_gait(Rider *r, Gait g, int64_t *out) {
    r->gait = g;
    switch (g) {
    case STAND: out[0] = r->id; return 5;
    case WALK: out[1] = r->id * 3; return 11;
    case RUN: out[2] = r->id ^ 77; return 23;
    case LEAP: out[3] = r->id - 9; return 1;
    }
    return 0;
}
API int is_running(Rider *r) { if (r->gait == RUN) { r->id = 7; return 3; } return 9; }
// d: objects of the frame.
API int look(Rider *r) {
    Hit hit;
    hit.what = r;
    if (!trace(r, &hit)) return hit.state;
    return hit.state + (int)hit.gait * 16;
}
API void guard(Rider *r) { Lock lock(r); r->id = 0; lock.open(); }
API void draw(Rider *r) {
    Vec a, b;
    a.x = r->at.x + 1; a.y = r->at.y; a.z = r->at.z;
    b.x = r->at.x; b.y = r->at.y * 2; b.z = r->at.z + 3;
    line(a, b);
}
// e: a reference to a value on its way out.
API int64_t give(int64_t n) { int64_t v = n * 5; return taken((int64_t &&)v) + v; }
