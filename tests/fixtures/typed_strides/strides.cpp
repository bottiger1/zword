#ifdef _MSC_VER
#define SHARED extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define SHARED extern "C" __attribute__((noipa))
#endif
#include <xmmintrin.h>
#ifdef _MSC_VER
extern "C" int _fltused = 0x9875;
#endif

typedef unsigned long long u64;

// Eighteen, twenty and twenty-four parameters: every one reaches the callee.
int total;
#define TEN int a0, int a1, int a2, int a3, int a4, int a5, int a6, int a7, int a8, int a9
#define TENTH int b0, int b1, int b2, int b3, int b4, int b5, int b6, int b7
#define EARLY a0 + 3 * a1 + 5 * a2 + 7 * a3 + 9 * a4 + a5 + a6 * 11 + a7 + a8 + a9 * 13
#define LATER b0 + 3 * b1 + 5 * b2 + 7 * b3 + 9 * b4 + b5 + b6 * 11 + b7
SHARED int many(TEN, TENTH) { return total += (EARLY) * (LATER); }
SHARED int most(TEN, TENTH, int c0, int c1) { return total += (EARLY) * (LATER) - c0 * c1; }
SHARED int more(TEN, TENTH, int c0, int c1, int c2, int c3, int c4, int c5)
{
    return total += (EARLY) * (LATER) - c0 * c1 + c2 * c3 * c4 - c5;
}
SHARED int pass_many(int k)
{
    return many(101, 102, 103, 104, 105, 106, 107, 108, 109, 110,
                111, 112, 113, 114, 115, 116, k + 117, 118) + 1;
}
SHARED int pass_most(int k)
{
    return most(101, 102, 103, 104, 105, 106, 107, 108, 109, 110,
                111, 112, 113, 114, 115, 116, 117, 118, k + 119, 120) + 1;
}
SHARED int pass_more(int k)
{
    return more(101, 102, 103, 104, 105, 106, 107, 108, 109, 110,
                111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, k + 124) + 1;
}

// An array of a class kept in a member of the type of its first base.
struct First { int f0, f1; };
struct Second { int s0, s1; };
struct Whole : First, Second { int w0, w1, w2, w3; };
struct Holder { long long pad; First *first; Whole *whole; int count; };

SHARED int read_whole(Holder *h, int k)
{
    Whole *w = static_cast<Whole *>(h->first);
    w[k].w1 = 7;
    return w[k + 1].s0;
}
SHARED void fill_whole(Holder *h, int k)
{
    First *f = h->first;
    if (k < h->count && f->f1 != 3) {
        static_cast<Whole *>(f)[k].w0 = f->f0;
        static_cast<Whole *>(f)[k].w3 = k;
    }
}
SHARED int read_first(Holder *h, int k) { return h->first[k].f1 + h->first[k + 1].f0; }
SHARED int read_right(Holder *h, int k) { return h->whole[k].w1 + h->whole[k + 1].s0; }

// The lanes above the root stay those the call returned.
#ifdef _MSC_VER
static __declspec(noinline) __m128 __vectorcall turned(const float *v)
#else
static __attribute__((noinline, noclone)) __m128 turned(const float *v)
#endif
{
    total += 5;
    return _mm_xor_ps(_mm_load_ss(v), _mm_set1_ps(-0.0f));
}
SHARED int root_lanes(const float *v) { return _mm_movemask_ps(_mm_sqrt_ss(turned(v))); }
SHARED int plain_lanes(const float *v) { return _mm_movemask_ps(turned(v)); }

// The step of the index in a variable: a loop keeps it for both arrays.
SHARED int walk_whole(Holder *h, int *marks, int n)
{
    int sum = 0;
    for (long long i = 0; i < n; i++) {
        marks[i * 4] = marks[i * 4 + 1];
        if (static_cast<Whole *>(h->first)[i].w1 != 3) {
            sum += static_cast<Whole *>(h->first)[i].w0;
            total++;
        }
    }
    return sum;
}
