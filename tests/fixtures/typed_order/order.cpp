// Calls that pass numbers and integers in turn. See README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define KEPT __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#define KEPT __attribute__((noinline, noipa))
#endif
volatile int sink;
struct Rec { int count; float part; double whole; const char *name; int more[8]; float parts[10]; };
struct Pair { float a, b; };
struct Big { long long v[4]; };
KEPT int one(float x, int n) { return sink = (int)(x * 2) - n; }
KEPT int one(int n, double x) { return sink = (int)(x * 3) + n; }
KEPT int mid(int a, float x, int b) { return sink = a * 5 + (int)x - b; }
KEPT int turn(double x, const char *s, float y, long long n) { return sink = (int)(x + y) + s[n]; }
KEPT int last(int n, const char *s, float x) { return sink = n + s[1] + (int)x; }
KEPT int many(int a, float x, int b, int c, int d, int e, int f, int g, int h) { return sink = a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8 + (int)x; }
KEPT int floats(float a, int n, float b, float c, float d, float e, float f, float g, float h, float i) { return sink = n + (int)(a - b * 2 + c * 3 + d - e * 5 + f - g * 7 + h - i * 9); }
KEPT int pair(Pair p, int n, float x) { return sink = (int)(p.a - p.b * 2 + x) + n; }
KEPT Big big(float x, int n) { Big b; b.v[0] = n; b.v[1] = (int)x; b.v[2] = sink; b.v[3] = 1; return b; }
KEPT int any(const char *s, ...) { return sink = s[0]; }
enum Kind { KIND_ONE = 1, KIND_FEW = 4 };
KEPT int two(float x, Kind k) { return sink = (int)(x * 8) - k; }
KEPT int two(long long n, unsigned k) { return sink = (int)n * 9 + k; }
struct Meter {
    int at;
    KEPT int set(float x, int n) { return sink = at + (int)(x * 4) - n; }
    virtual int put(float x, int n);
    virtual int put(int n, float x);
    virtual int cut(double x, const char *s);
};
int Meter::put(float x, int n) { return sink = (int)(x * 6) - n; }
int Meter::put(int n, float x) { return sink = (int)(x * 7) + n; }
int Meter::cut(double x, const char *s) { return sink = (int)x + s[0]; }
KEPT int pick(int n, float x, const int *p) { return sink = n + (int)x + *p; }
KEPT int pick(int n, float x, bool p) { return sink = n - (int)x + p; }
KEPT int look(const Pair &p, float x) { return sink = (int)(p.b * 2 + x); }
KEPT int look(int n, float x) { return sink = (int)(n * 2 + x); }
KEPT int far(int a, int b, int c, int d, double x) { return sink = a + b * 2 + c * 3 + d * 4 + (int)x; }
KEPT int far(int a, int b, int c, int d, long long n) { return sink = a + b * 2 + c * 3 + d * 5 + (int)n; }
KEPT int some(float x, int n, ...) { return sink = (int)x + n; }
struct Gauge {
    int at;
    Pair pair;
    virtual int tie(unsigned a, unsigned b);
    virtual int tie(float a, float b);
};
struct Dial : Gauge { int extra; };
int Gauge::tie(unsigned a, unsigned b) { return sink = a ^ b * 3; }
int Gauge::tie(float a, float b) { return sink = (int)a ^ (int)b * 5; }
struct Valve {
    int at;
    bool open;
    virtual int turn_to(float x, const int &n);
    virtual int turn_to(float x, bool n);
};
int Valve::turn_to(float x, const int &n) { return sink = (int)(x * 8) - n; }
int Valve::turn_to(float x, bool n) { return sink = (int)(x * 9) - n; }
KEPT int see(Pair &p, float x, const char *s) { return sink = (int)(p.a * 2 + x) + s[0]; }
KEPT int see(const Pair &p, float x, const char *s) { return sink = (int)(p.a * 3 + x) + s[0]; }
KEPT int nil(Rec *r, decltype(nullptr) p) { return sink = r->count; }
KEPT int nil(Rec *r, void *p) { return sink = r->more[0]; }
struct Spring { int at; virtual int pull(float x, int n); virtual int hold(float x, int n); };
struct Coil { int at; virtual int pull(float x, int n, ...); virtual int push(Big b, float x, int n); };
int Spring::pull(float x, int n) { return sink = (int)(x * 2) - n; }
int Spring::hold(float x, int n) { return sink = (int)(x * 3) - n; }
int Coil::pull(float x, int n, ...) { return sink = (int)(x * 4) - n; }
int Coil::push(Big b, float x, int n) { return sink = (int)(x * 5) - n + (int)b.v[0]; }
API int a0(Rec *r) { return one(r->part, r->count) + 1; }
API int a1(Rec *r) { return one(r->count, r->whole) + 1; }
API int a2(Rec *r) { return mid(r->count, r->part, 7) + 1; }
API int a3(Rec *r) { return turn(r->whole, r->name, r->part, r->count) + 1; }
API int a4(Rec *r) { return last(r->count, "text", r->part) + 1; }
API int a5(Rec *r) { return one(r->part, one(r->parts[1], r->more[1])) + 1; }
API int a6(Rec *r) { return many(1, r->part, 2, 3, 4, 5, 6, 7, r->count) + 1; }
API int a7(Rec *r) { return floats(r->parts[0], r->count, r->parts[1], r->parts[2], r->parts[3], r->parts[4], r->parts[5], r->parts[6], r->parts[7], r->parts[8]) + 1; }
API int a8(Rec *r, Pair *p) { return pair(*p, r->count, r->part) + 1; }
API int a9(Rec *r, Big *b) { *b = big(r->part, r->count); return 1; }
API int b0(Rec *r) { return any("%f %d", r->whole, r->count) + 1; }
API int c0(Meter *m, Rec *r) { return m->set(r->part, r->count) + 1; }
API int c1(Meter *m, Rec *r) { return m->put(r->part, r->count) + 1; }
API int c2(Meter *m, Rec *r) { return m->put(r->count, r->part) + 1; }
API int c3(Meter *m, Rec *r) { return m->cut(r->whole, r->name) + 1; }
API int d0(int n, Rec *r) { return one(r->part, n) + one(r->parts[2], 3); }
API int d1(Rec *r) { if (one(r->part, 4) > 3) return mid(1, r->parts[3], r->count); return 2; }
API int e0(Rec *r) { return two(r->part, (Kind)r->count) + 1; }
API int e1(Rec *r) { return two(r->part, KIND_FEW) + 1; }
API int f0(Rec *r, Dial *s) { return pick(r->count, r->part, &s->at) + 1; }
API int f1(Rec *r) { return pick(r->count, r->part, r->more[1] > 3) + 1; }
API int f2(Rec *r, Dial *s) { return look(s->pair, r->part) + 1; }
API int f3(Rec *r) { return far(1, 2, 3, r->count, r->whole) + 1; }
API int f4(Gauge *g, Rec *r) { return g->tie((unsigned)r->count, (unsigned)r->more[1]) + 1; }
API int f5(Rec *r) { int n = some(r->part, r->count, 5); return mid(r->count, r->part, 3) + n; }
API int g0(Valve *v, Rec *r) { return v->turn_to(r->part, v->at) + 1; }
API int g1(Rec *r, Pair *p) { return see(*(const Pair *)p, r->part, "ab") + 1; }
API int g2(Rec *r, Pair *p) { return see(*p, r->part, "ab") + 1; }
API int g3(Rec *r) { return nil(r, nullptr) + 1; }
API int h0(Spring *s, Coil *c, Rec *r) { return s->pull(r->part, r->count) + c->pull(r->part, r->count, 5); }
API int h1(Spring *s, Coil *c, Big *b, Rec *r) { return s->hold(r->part, r->count) + c->push(*b, r->part, r->count); }
API void make(void *at) { static Meter one; static Gauge two; *(Meter **)at = &one; ((Gauge **)at)[1] = &two; static Valve three; static Spring four; static Coil five; ((Valve **)at)[2] = &three; ((Spring **)at)[3] = &four; ((Coil **)at)[4] = &five; }
