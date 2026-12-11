/* Fixture: System V results in two registers, run as the structures
 * they are (the harness compares both eightbytes): RAX:RDX, XMM0:XMM1 and
 * RAX with XMM0 in either order, a 128-bit product whose low half both
 * registers read, three floats with two packed in XMM0, a pair handed on
 * from a callee and a scalar caller of one. Linux only: Microsoft x64
 * returns these in memory. */
#include "t1corpus.h"

typedef struct { long a, b; } ll_t;           /* t1-pair ll_t rax:64 rdx:64 */
typedef __int128 i128_t;                      /* t1-pair i128_t rax:64 rdx:64 */
typedef unsigned __int128 u128_t;             /* t1-pair u128_t rax:64 rdx:64 */
typedef struct { int a; int b; long c; } il_t; /* t1-pair il_t rax:64 rdx:64 */
typedef struct { long a; double b; } ld_t;    /* t1-pair ld_t rax:64 xmm0:64 */
typedef struct { double a; long b; } dl_t;    /* t1-pair dl_t xmm0:64 rax:64 */
typedef struct { double a, b; } dd_t;         /* t1-pair dd_t xmm0:64 xmm1:64 */
typedef struct { float a, b, c; } fff_t;      /* t1-pair fff_t xmm0:64 xmm1:32 */

T1_NOINLINE T1 ll_t r_ll(int64_t a) { ll_t r = { a * 3, a ^ 5 }; return r; }
T1_NOINLINE T1 i128_t r_i128(int64_t a, int64_t b) { return (__int128)a * b + 1; }
T1_NOINLINE T1 u128_t r_u128(uint64_t a) { return ((unsigned __int128)a << 64) | (a >> 1); }
T1_NOINLINE T1 il_t r_il(int32_t a, int64_t c) { il_t r = { a, a + 1, c }; return r; }
T1_NOINLINE T1 ld_t r_ld(int64_t a, double d) { ld_t r = { a + 1, d * 2.0 }; return r; }
T1_NOINLINE T1 dl_t r_dl(int64_t a, double d) { dl_t r = { d * 3.0, a - 1 }; return r; }
T1_NOINLINE T1 dd_t r_dd(double a, double b) { dd_t r = { a + b, a - b }; return r; }
T1_NOINLINE T1 fff_t r_fff(float a) { fff_t r = { a, a * 2, a * 3 }; return r; }
T1_NOINLINE T1 fff_t v_add(float ax, float ay, float az, float bx, float by, float bz) {
    fff_t r = { ax + bx, ay + by, az + bz };
    return r;
}
T1_NOINLINE T1 fff_t v_scale(const fff_t *a, float s) {
    fff_t r = { a->a * s, a->b * s, a->c * s };
    return r;
}
T1_NOINLINE T1 ll_t r_tail(int64_t a) { return r_ll(a + 1); }
T1_NOINLINE T1 ll_t r_cond(int64_t a) {
    if (a < 0) {
        ll_t z = { 0, 0 };
        return z;
    }
    return r_ll(a);
}
T1_NOINLINE T1 ll_t l_pair(int64_t a) {
    ll_t r = { a * 7, a + 9 };
    if (a > 100) r.b = a * a;
    return r;
}
T1_NOINLINE T1 int64_t use_pair(int64_t a) {
    ll_t r = l_pair(a);
    return r.a - r.b;
}
