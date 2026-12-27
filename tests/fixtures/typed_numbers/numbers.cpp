// Numbers given to one of several functions of a name. See README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define KEPT __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#define KEPT __attribute__((noinline, noipa))
#endif
enum Kind { KIND_ONE = 1, KIND_FEW = 4 };
volatile int sink;
struct Rec {
    int count; unsigned flags; short small; signed char tiny; bool on; long long big;
    unsigned long long huge; float part; double whole; Kind kind; unsigned char byte; char letter;
};
KEPT int pick(int v) { return sink = v; }
KEPT int pick(long long v) { return sink = (int)(v >> 3); }
KEPT int pick(unsigned v) { return sink = v / 3; }
KEPT int wide(int v) { return sink = v + 5; }
KEPT int wide(unsigned long long v) { return sink = (int)(v >> 5); }
KEPT int part(float v) { return sink = (int)(v * 2); }
KEPT int part(int v) { return sink = v ^ 9; }
KEPT int yes(bool v) { return sink = v ? 3 : 4; }
KEPT int yes(int v) { return sink = v - 7; }
KEPT int kind(Kind v) { return sink = v * 3; }
KEPT int kind(int v) { return sink = v * 5; }
KEPT int text(const char *v) { return sink = v ? *v : 1; }
KEPT int text(int v) { return sink = v * 9; }
KEPT int letter(char v) { return sink = v + 1; }
KEPT int letter(int v) { return sink = v + 2; }
KEPT int letter(unsigned char v) { return sink = v + 3; }
KEPT int lone(long long v) { return sink = (int)(v >> 7); }
KEPT int lone(const char *v, int by) { return sink = v[by]; }
KEPT int two(const char *v, long long by) { return sink = v[by]; }
KEPT int two(int v, int by) { return sink = v - by; }
KEPT int think(float at, const char *why) { return sink = (int)(at * 3) + (why ? *why : 2); }
KEPT int think(int which, float at) { return sink = which + (int)at; }
KEPT int both(const char *v, float by) { return sink = (v ? *v : 5) + (int)(by * 4); }
KEPT int both(int v, int by) { return sink = v - by * 3; }
typedef int Bell(int);
KEPT int ring(Bell *v, const char *by) { return sink = v(3) + (by ? *by : 6); }
KEPT int ring(Rec *v, Bell *by) { return sink = v->count + (by ? 1 : 7); }
KEPT int bell(int v) { return sink = v + 11; }
struct Meter {
    int at;
    KEPT int set(int v) { return sink = at + v; }
    KEPT int set(long long v) { return sink = at + (int)(v >> 9); }
    virtual int put(int v);
    virtual int put(long long v);
    virtual int put(short v);
};
int Meter::put(int v) { return sink = v; }
int Meter::put(long long v) { return sink = (int)(v >> 4); }
int Meter::put(short v) { return sink = v * 7; }
API int a0(Rec *r) { return pick((long long)r->count) + 1; }
API int a1(Rec *r) { return pick(r->count) + 1; }
API int a2(Rec *r) { return pick(r->flags) + 1; }
API int a3(Rec *r) { return pick((int)r->flags) + 1; }
API int a4(Rec *r) { return pick((long long)r->small) + 1; }
API int a5(Rec *r) { return pick(r->big) + 1; }
API int a6() { return pick(7LL) + 1; }
API int a7() { return pick(7) + 1; }
API int b0(Rec *r) { return wide((unsigned long long)r->flags) + 1; }
API int b1(Rec *r) { return wide((int)r->huge) + 1; }
API int c0(Rec *r) { return part(r->part) + 1; }
API int c1(Rec *r) { return part((int)r->part) + 1; }
API int d0(Rec *r) { return yes(r->on) + 1; }
API int d1(Rec *r) { return yes(r->count > 4) + 1; }
API int d2(Rec *r) { return yes((int)(r->count > 4)) + 1; }
API int e0(Rec *r) { return kind(r->kind) + 1; }
API int e1(Rec *r) { return kind((int)r->kind) + 1; }
API int e2(Rec *r) { return kind((Kind)r->count) + 1; }
API int f0() { return text((const char *)0) + 1; }
API int f1() { return text(0) + 1; }
API int g0(Rec *r) { return letter(r->letter) + 1; }
API int g1(Rec *r) { return letter((int)r->letter) + 1; }
API int g2(Rec *r) { return letter(r->byte) + 1; }
API int h0(Rec *r) { return lone(r->count) + 1; }
API int h1(Rec *r) { return two("some", r->count) + 1; }
API int m0(Meter *m, Rec *r) { return m->set((long long)r->count) + 1; }
API int m1(Meter *m, Rec *r) { return m->set(r->count) + 1; }
API int n0(Meter *m, Rec *r) { return m->put((long long)r->count) + 1; }
API int n1(Meter *m, Rec *r) { return m->put(r->count) + 1; }
API int n2(Meter *m, Rec *r) { return m->put((short)r->count) + 1; }
API int n3(Meter *m, Rec *r) { return m->put((int)r->small) + 1; }
API int o0(Rec *r) { return think(r->part, 0) + 1; }
API int o1(Rec *r) { return think(r->part + 1.5f, 0) + 1; }
API int o2(Rec *r) { return think(r->count, r->part) + 1; }
API int o3(Rec *r) { return both((const char *)0, r->part) + 1; }
API int o4() { return ring(bell, 0) + 1; }
API int o5(Rec *r) { return ring(r, 0) + 1; }
API void make(void *at) { static Meter one; *(Meter **)at = &one; }
