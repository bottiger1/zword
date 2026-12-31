// Functions only this file calls, so what the callers read after the call
// says what comes back.
#include <stdarg.h>
#define N static __attribute__((noipa))
#define E __attribute__((noipa))
struct Vec { float x, y, z; };
struct Two { double a, b; };
struct Mix { float a; double b; };
struct Flat { float x, y; };
struct Ent { long tag; Vec pos, off; float scale; double weight; Two pair; Flat held; };
extern "C" {
double source(double);
float fsource(float);
void touch(void *);
int vlog(const char *, va_list);
double kept;
float kept_f;
int ids[8];

// Two registers; the callers take the first member alone.
N Vec corner(Ent *e, int i) {
    switch (i) {
    case 1: return Vec{e->pos.x, e->off.y, e->pos.z};
    case 2: return e->off;
    case 3: return Vec{e->off.x, e->pos.y, e->scale};
    }
    return e->pos;
}
N Vec turned(Ent *e) { return Vec{0, e->scale, 0}; }
N Vec moved(Ent *e) { Vec v = e->pos; touch(e); v.x += e->scale; return v; }
N Two both(Ent *e, int i) { if (i) return Two{e->weight, 1.0}; return e->pair; }
N Mix mixed(Ent *e) { return Mix{e->scale, e->weight}; }
N _Complex double product(double a, double b) { _Complex double r; __real__ r = a * b; __imag__ r = a + b; return r; }
E void take_first(Ent *e, float *o, double *d, int i) {
    o[0] = corner(e, i).x;
    o[1] = turned(e).x;
    o[2] = moved(e).x;
    d[0] = both(e, i).a;
    o[3] = mixed(e).a;
    d[1] = __real__ product(d[0], 2);
}
// Two numbers in one register.
N Flat flat(Ent *e) { return Flat{e->pos.x, e->off.y}; }
N Flat held(Ent *e) { return e->held; }
E void take_flat(Ent *e, float *o, Flat *f) { o[0] = flat(e).x; *f = held(e); }

// One number.
N double weight(Ent *e) { return e->weight; }
N double chosen(Ent *e, int i) { if (i > 3) return e->weight; return source(2.0); }
N double noted(double a) { double r = source(a); kept = r; return r; }
N float scale(Ent *e) { float r = fsource(e->scale); kept_f = r; return r; }
N float picked(Ent *e, int i) { if (i > 3) return e->scale; return fsource(2.0f); }
E void take_one(Ent *e, float *o, double *d, int i) {
    d[0] = weight(e);
    d[1] = chosen(e, i);
    d[2] = noted(d[1]);
    o[0] = scale(e);
    o[1] = picked(e, i);
}
// One number no caller stores: each hands it to the next call.
N void put(Ent *e, float a) { e->scale = a * 2; touch(e); }
N float part(Ent *e) { float r = fsource(e->scale); kept_f = r; return r; }
E void hand_on(Ent *e) { put(e, part(e)); e->tag++; }

// A `double` of which the callers take the low 4 bytes, then all of it.
static inline float low(double d) { float f; __builtin_memcpy(&f, &d, 4); return f; }
double (*ways[2])(double);
N double stored(void) { ids[0]++; return kept; }
N double tailed(double a) { ids[1]++; return source(a); }
N double pointed(double a) { ids[2]++; return ways[ids[0] & 1](a); }
E void take_low(float *o, double *d) {
    double r = stored();
    o[0] = low(r);
    d[0] = r;
    r = tailed(r);
    o[1] = low(r);
    d[1] = r;
    r = pointed(r);
    o[2] = low(r);
    d[2] = r;
}

// Nothing; XMM0 holds what the last call left.
__attribute__((format(printf, 1, 2))) N void say(const char *f, ...) { va_list a; va_start(a, f); vlog(f, a); va_end(a); }
N void fill(Ent *e) { kept = source(e->weight); }
N void fill_ones(Ent *e) { kept = source(e->weight + 1); }
N void fill_said(Ent *e) { kept = source(e->weight + 2); }
N void fill_long(Ent *e) { kept = source(e->weight + 3); }
E void after_ones(Ent *e, int *o) { fill_ones(e); for (int i = 0; i < 4; i++) o[i] = -1 - ids[i]; touch(o); e->tag++; }
E void after_all(Ent *e, int *o) { fill(e); o[0] = o[1] = o[2] = o[3] = -1; touch(o); e->tag++; }
E void after_said(Ent *e) { fill_said(e); say("done"); e->tag++; }
E void after_long(Ent *e, long double *o) { fill_long(e); o[1] = __builtin_fmodl(o[0], 1.0L); touch(o); e->tag++; }

// Nothing, and XMM0 as it was: -fipa-ra keeps the caller's number there.
static __attribute__((noinline, noclone)) void mark(Ent *e) { e->tag = 1; }
E void around(Ent *e, float a) { mark(e); put(e, a); }
}
