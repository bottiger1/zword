// An override reached through a second base (its `this` is adjusted) and
// __vectorcall functions returning homogeneous aggregates in XMM
// registers, for the PDB signature tests. Synthetic names only. No C
// runtime: see build.sh.
#include <xmmintrin.h>
extern "C" int _fltused = 0;

struct Quad {
    __m128 lo, hi;
};
struct Trio {
    float x, y, z;
};

int seen_a, seen_b, seen_c;

struct __declspec(dllexport) Left {
    int left;
    __declspec(noinline) virtual int left_value(int k);
};
struct __declspec(dllexport) Right {
    int right;
    long long wide;
    __declspec(noinline) virtual int right_value(int k);
};
struct __declspec(dllexport) Both : Left, Right {
    int own;
    __declspec(noinline) int right_value(int k) override;
};
int Left::left_value(int k) { return left + k; }
int Right::right_value(int k) { return right + k; }
int Both::right_value(int k) { return own * 3 + left + right + k; }

struct __declspec(dllexport) Mixer {
    int count;
    __declspec(noinline) Quad __vectorcall spread(int a, int b, float f, int c);
};
Quad __vectorcall Mixer::spread(int a, int b, float f, int c) {
    seen_a = a;
    seen_b = b;
    seen_c = c;
    Quad q;
    q.lo = _mm_set1_ps(f);
    q.hi = q.lo;
    return q;
}

extern "C++" __declspec(dllexport) __declspec(noinline) Quad __vectorcall splat(int a, int b, float f) {
    seen_a = a;
    seen_b = b;
    Quad q;
    q.lo = _mm_set1_ps(f);
    q.hi = q.lo;
    return q;
}

extern "C++" __declspec(dllexport) __declspec(noinline) Trio __vectorcall triple(int a, int b) {
    seen_a = a;
    seen_b = b;
    Trio t;
    t.x = (float)a;
    t.y = (float)b;
    t.z = 1.0f;
    return t;
}
