/* Three builds (BUILD 0: S, the shared build; 1: X; 2: Y) of two units
 * whose static functions and tables carry the same names. In Y, f_move
 * and f_tbl lie in the second unit: they call or read that unit's statics,
 * whose code differs, though their own instructions are those of X.
 * f_named calls a function whose name is unique and whose code is the
 * same in X and Y: its change is made the same way in both. */
#define KEEP __attribute__((noinline))

KEEP static int helper(int a) { return a + 1; }
int use_one(int a) { return helper(a) * 3; }
KEEP static int kfn(int a) { return a + 100; }
KEEP static int kgn(int a) { return a + 101; }
int use_k_one(int a) { return kfn(a) + kgn(a); }

KEEP int unique_helper(int a) { return a * 7 + 1; }
int f_named(int a) { return unique_helper(a) + (BUILD == 0 ? 1 : 2); }

#if BUILD != 2
int f_move(int a) { return helper(a) + (BUILD == 0 ? 1 : 2); }
static int (*const tbl[2])(int) = {kfn, kgn};
int f_tbl(int a) { return tbl[a & 1](a) + (BUILD == 0 ? 1 : 2); }
#endif
