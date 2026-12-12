/* Parameters typed by debug information that the code uses with the other
   signedness or another width: each use computes as the code does (a
   compare, shift or division the code does unsigned, a value it zero- or
   sign-extends), and the unoptimized code's spill slots keep their own
   names. */
/* t1-raw */
#include "t1corpus.h"

/* t1-types */
struct q3 { int32_t a; int32_t b; };
/* t1-types-end */

T1_NOINLINE T1 int64_t pp_cmp(int64_t x, int64_t y) { return (uint64_t)x < (uint64_t)y; }
T1_NOINLINE T1 int64_t pp_shr(int64_t x) { return (int64_t)((uint64_t)x >> 3); }
T1_NOINLINE T1 int64_t pp_div(int64_t x) { return (int64_t)((uint64_t)x / 7); }
T1_NOINLINE T1 int64_t pp_w32(int32_t x) { return (uint32_t)x; }
T1_NOINLINE T1 int64_t pp_w8(int8_t x) { return (uint8_t)x + 1; }
T1_NOINLINE T1 int64_t pp_u32(uint32_t x) { return (int32_t)x >> 1; }
T1_NOINLINE T1 int64_t pp_ucmp(uint64_t x) { return (int64_t)x < 5; }
T1_NOINLINE T1 int64_t pp_ptrb(struct q3 *p, int64_t i) { return *(int32_t *)((char *)p + (i & 15)); }
T1_NOINLINE T1 int64_t pp_ptri(struct q3 *p, int64_t i) { return p[i & 3].b; }
T1_NOINLINE T1 int64_t pp_mix(int16_t s, uint16_t u) { return (uint16_t)s > u ? s : (int16_t)u; }
