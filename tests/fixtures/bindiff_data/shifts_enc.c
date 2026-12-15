/* Shifts whose operands change encoding between builds: a bound crossing
   127 (a one-byte immediate becomes a four-byte one), a member offset
   crossing 127 (a one-byte displacement becomes a four-byte one), a
   32-bit constant crossing the sign bit, and a pair whose only change is
   which register is which. Build with -DEDIT_new for the new build. */
#define N __attribute__((noinline, noipa))
#ifdef EDIT_new
#define BOUND 200
#define PAD char pad[16];
#define TOP 0x80000000u
#else
#define BOUND 100
#define PAD
#define TOP 0x7fffffffu
#endif
N long w_0(long x) { return x > BOUND ? 11 : 0; }
N long w_1(long x) { return x > BOUND ? 22 : 0; }
N long w_2(long x) { return x > BOUND ? 33 : 0; }
N long w_3(long x) { return x > BOUND ? 44 : 0; }
struct S { char head[0x70]; PAD long a; long b; };
N long o_0(struct S *s) { return s->b; }
N long o_1(struct S *s) { return s->b * 3; }
N unsigned t_top(void) { return TOP; }
#ifdef EDIT_new
N long r_sub(long a, long b) { return b - a; }
#else
N long r_sub(long a, long b) { return a - b; }
#endif
