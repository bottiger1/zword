/* A hardened image whose clears of registers that never hold a result all
   end in VEX `vxorps` before the return (-mavx -fzero-call-used-regs=used):
   i_fwd clears RAX alone after its call. */
#define EXPORT __attribute__((visibility("default"), noinline))
double (*volatile pd)(void);
EXPORT double i_fwd(void) { return pd(); }
EXPORT double hf(long a, long b, double x, double y) { return x * (double)a + y * (double)b; }
EXPORT double hg(long a, long b, double x, double y) { return x / (double)a - y * (double)(b + 1); }
EXPORT double hh(long a, double x, double y) { return x * y - (double)a; }
