// Calls and functions where a register no source argument put there stands in
// a place the callee may or may not have.
typedef unsigned long long u64;
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport) NI
extern "C" int _fltused = 0;
#else
#define NI __attribute__((noinline))
#define EX extern "C" NI
#endif
volatile int st[256];

#ifdef _MSC_VER
// `ignores` never reads its second parameter, a `double` in XMM1, and passes
// a `float` in XMM1 itself: RDX is a parameter of neither.
extern "C" NI int reads(int a, float b, bool c) { return st[a & 7] + (int)b + c; }
extern "C" NI void ignores(short a, double b, u64 c, short d, double e) {
    st[1] = reads(712, (float)(a + 53), (bool)(c + 674)) + d + (int)e;
}
EX int passes(void) {
    ignores(172, 755.0, 518, 318, 492.0);
    return st[3];
}
#else
typedef int (*Two)(int, int);
extern "C" { Two hook; }

// One parameter each; the symbols do not say that there is no `this`.
namespace ns {
NI int two(int a, int b) { return st[a] - st[b]; }
NI void one(unsigned long a) {
    for (int i = 0; i < st[7]; i++) st[2] += two((int)a, 5);
    st[6] = 19;
}
NI int open(int a) { return ((int (*)(int))hook)(a) + 1; }
}
struct S {
    int k;
    NI static int stat(int a);
    NI int member(int a);
};
int S::stat(int a) {
    for (int i = 0; i < st[7]; i++) st[2] += ns::two(a, 5);
    return st[3];
}
int S::member(int a) { return st[a] * k; }

// RSI still holds what the function received, or a product it stored.
EX long asks_one(double x, long a) {
    st[8] = (int)x;
    st[9] = st[3] - st[4] * st[5];
    ns::one(a);
    return st[1];
}
EX int asks_static(int a) {
    st[8] = st[3] * 7 + st[4] * st[5];
    return S::stat(a) + 1;
}
// `open` hands its registers on to code nobody knows.
EX int asks_open(int a) {
    st[8] = st[3] * 7 + st[4] * st[5];
    return ns::open(a) + 1;
}
EX int asks_member(S *s, int a) { return s->member(a + 1) + 1; }

// Overloads print alike; the second ignores a parameter it has.
NI long alike(long a) { return st[a]; }
NI long alike(long a, long b) { return st[a + 1]; }
EX long asks_alike(const long *p) {
    long q = p[2];
    st[9] = (int)q;
    if (q > 100) return alike(p[1], q) + 1;
    return alike(p[3]) + 2;
}

struct Base {
    int q;
    Base(int a, int b, int c, int d);
    virtual int get();
};
NI Base::Base(int a, int b, int c, int d) : q(a - b + c * d) {}
int Base::get() { return q; }
// The most derived object calls `Base`: `Mid` is passed `this` and the VTT.
struct Mid : virtual Base {
    using Base::Base;
    int w = st[5], w2 = st[6];
};
struct Low1 : Mid { int z; Low1(int a, int b); };
struct Low2 : Mid { int z; Low2(int a, int b); };
Low1::Low1(int a, int b) : Base(a, b, 1, 2), Mid(a, 7, 3, 4), z(b) {}
Low2::Low2(int a, int b) : Base(a, b, 5, 2), Mid(a, 7, 3, b), z(b + 1) {}
// `Side` calls `Base` itself, and has a VTT for `Other`.
struct Other { int o; Other(); virtual int also(); };
NI Other::Other() : o(st[9]) {}
int Other::also() { return o; }
struct Side : Base, virtual Other {
    using Base::Base;
    int w = st[5], w2 = st[6];
};
struct Under1 : Side { int z; Under1(int a, int b); };
struct Under2 : Side { int z; Under2(int a, int b); };
Under1::Under1(int a, int b) : Side(a, 7, 3, 4), z(b) {}
Under2::Under2(int a, int b) : Side(a, 7, 3, b), z(b + 1) {}
#endif
