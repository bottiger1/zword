/* A result 0 after a call through a pointer that may return a double:
   `call rax; xor eax, eax; ret` is `r_zero` anywhere, and `i_fwd` built to
   clear the registers it used (-fzero-call-used-regs=used-gpr: RAX alone).
   zr_hard: every function so; zr_plain: none; zr_mixed: `i_fwd` and
   `i_arg` alone, by attribute (`i_arg` also clears RDI). `h_sum` makes a
   hardened image show clears of registers that never hold a result. */
#define EXPORT __attribute__((visibility("default"), noinline))
#ifdef MIXED
#define HARD __attribute__((zero_call_used_regs("used-gpr")))
#else
#define HARD
#endif
double (*volatile pd)(void);
double (*volatile pa)(long);
EXPORT HARD double i_fwd(void) { return pd(); }
EXPORT HARD double i_arg(long a) { return pa(a * 3); }
EXPORT long r_zero(void) { pd(); return 0; }
EXPORT long h_sum(long a, long b, long c) { return a * b + c; }
EXPORT long h_sum2(long a, long b, long c) { return a - b * c; }
