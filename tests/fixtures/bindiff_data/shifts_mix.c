/* A pair whose shift is in a row and that changes a register too, a pair
   whose only change is that shift, and a pair whose only change is a
   register. Build with -DEDIT_new for the new build. */
#define N __attribute__((noinline, noipa))
#ifdef EDIT_new
#define K 0x1006
#define SEL b
#else
#define K 0x1005
#define SEL a
#endif
N long g_mix(long *p, long a, long b) { p[0] = SEL; return p[1] + K; }
N long g_one(long *p) { return p[1] * 3 + K; }
N long g_reg(long *p, long a, long b) { p[0] = SEL; return 0; }
