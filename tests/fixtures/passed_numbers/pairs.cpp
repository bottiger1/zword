// A structure of two vectors that `__vectorcall` passes in XMM0 and XMM1, beside
// an integer in RDX: the callee takes both registers of the second position.
// Built by build.sh into pairs.dll.
#include <xmmintrin.h>
#define API extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;

struct Row { int count; float sides[8]; };
struct Pair { __m128 first, second; };
typedef void(__vectorcall *Use)(Pair, int, Row *);

extern "C" volatile int steps;
volatile int steps;
float level;
Row *row;
Use use;

API void __vectorcall take(Pair p, int n, Row *r, Use f) {
    r->count = n;
    steps++;
    f(p, n, r);
    steps++;
}

// Each stores the first lane of the second vector and hands the pair on.
API void __vectorcall of_nobody(Pair p) { _mm_store_ss(&level, p.second); steps++; take(p, 3, row, use); steps++; }
API void __vectorcall of_lanes(Pair p) { _mm_store_ss(&level, p.second); steps++; take(p, 3, row, use); steps++; }
API void __vectorcall of_one(Pair p) { _mm_store_ss(&level, p.second); steps++; take(p, 3, row, use); steps++; }

// A `float` with three more above it, and one with zeros.
API void give_lanes(Row *r) {
    __m128 v = _mm_loadu_ps(r->sides + 4);
    Pair p = {_mm_loadu_ps(r->sides), _mm_add_ss(v, v)};
    of_lanes(p);
    steps++;
}
API void give_one(Row *r) {
    Pair p = {_mm_loadu_ps(r->sides), _mm_load_ss(r->sides + 4)};
    of_one(p);
    steps++;
}
