/* Fixture: System V results in XMM0 and XMM1 whose parts reach the
 * registers by way of the stack, as g++ and gcc move a structure: stored
 * member by member and loaded in eightbytes, or copied from memory in
 * eightbytes and read by member. Three floats (two in XMM0, one in XMM1),
 * two doubles, a float with a double, and four floats; and what shares the
 * registers with them and is no pair: one number, two floats in XMM0 alone.
 * Linux only:
 * Microsoft x64 returns these in memory. */
/* t1-gcc */
#include "t1corpus.h"

typedef struct { float x, y, z; } v3_t;       /* t1-pair v3_t xmm0:64 xmm1:32 */
typedef struct { double a, b; } w2_t;         /* t1-pair w2_t xmm0:64 xmm1:64 */
typedef struct { float a; double b; } fd_t;   /* t1-pair fd_t xmm0:32 xmm1:64 */
typedef struct { float a, b, c, d; } f4_t;    /* t1-pair f4_t xmm0:64 xmm1:64 */

typedef struct { v3_t pos, off; float scale; } ent_t;

T1_NOINLINE T1 v3_t w_corner(const ent_t *e, int32_t i) {
    v3_t r = e->pos;
    switch (i & 3) {
    case 1: r.y = e->off.y; break;
    case 2: r = e->off; break;
    case 3: r.x = e->off.x; r.z = e->scale; break;
    }
    return r;
}
T1_NOINLINE T1 v3_t w_sum(const ent_t *e) {
    v3_t r = { e->pos.x + e->off.x, e->pos.y + e->off.y, e->pos.z + e->off.z };
    return r;
}
T1_NOINLINE T1 v3_t w_turn(const ent_t *e) { v3_t r = { 0, e->scale, 1 }; return r; }
T1_NOINLINE T1 v3_t w_keep(ent_t *e, float s) {
    v3_t r = e->pos;
    e->pos = e->off;
    r.x += s;
    return r;
}
T1_NOINLINE T1 v3_t w_early(const ent_t *e, int32_t n) {
    v3_t r = { 0, 0, 0 };
    if (n < 0) return e->off;
    if (n > 5) r.y = e->scale; else r.z = e->pos.z;
    return r;
}
T1_NOINLINE T1 v3_t w_hand(const ent_t *e) { v3_t r = w_sum(e); r.y = -r.y; return r; }
T1_NOINLINE T1 w2_t w_two(const w2_t *p, int32_t i) {
    w2_t r = *p;
    if (i > 0) r.b = i;
    return r;
}
T1_NOINLINE T1 fd_t w_mixed(float a, double b) { fd_t r = { a * 2, b + 1 }; return r; }
T1_NOINLINE T1 f4_t w_four(const ent_t *e) {
    f4_t r = { e->pos.x, e->off.y, e->pos.z, e->scale };
    return r;
}
T1_NOINLINE T1 float w_first(const ent_t *e) { return w_corner(e, 2).x + w_sum(e).x; }
T1_NOINLINE T1 double w_number(const double *p, double a) { return p[0] * a + p[1]; }
T1_NOINLINE T1 double w_loaded(const double *p, int32_t i) { return i > 0 ? p[1] : p[0]; }
