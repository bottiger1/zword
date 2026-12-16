/* The second unit of residue_units_1.c's builds. */
#define KEEP __attribute__((noinline))

KEEP static int helper(int a) { return a * 2; }
int use_two(int a) { return helper(a) * 5; }
KEEP static int kfn(int a) { return a * 200; }
KEEP static int kgn(int a) { return a * 201; }
int use_k_two(int a) { return kfn(a) + kgn(a); }

#if BUILD == 2
int f_move(int a) { return helper(a) + 2; }
static int (*const tbl[2])(int) = {kfn, kgn};
int f_tbl(int a) { return tbl[a & 1](a) + 2; }
#endif
