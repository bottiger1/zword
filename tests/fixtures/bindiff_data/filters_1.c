/* Diffs filtered by other diffs and by names, unit 1. VER 0 = build A, 1 = S
 * (shared by the diffs A->S and S->C), 2 = C, 3 = S2 (S with one byte more in
 * a string: a different build that has every name of S). Each function's
 * comment says where it changes. */
#include <stdio.h>
#define N __attribute__((noinline))
volatile int sink;
N int f_same(int x) { return x * 3 + 1; }                       /* never changes */
#if VER == 0
N int f_ab(int x) { return x * 5 + 2; }                         /* changes A->S only */
N int f_both(int x) { return x * 7 + 3; }                       /* changes A->S and S->C */
#else
N int f_ab(int x) { return x * 5 + 9; }
#if VER == 2
N int f_both(int x) { return x * 7 + 11 + sink; }
#else
N int f_both(int x) { return x * 7 + 10; }
#endif
#endif
#if VER == 2
N int f_sc(int x) { return x * 9 - sink; }                      /* changes S->C only */
#else
N int f_sc(int x) { return x * 9 + 4; }
#endif
#if VER != 2
N int f_gone(int x) { return x * 11 + sink * 2; }               /* in A and S, removed in C */
#endif
#if VER >= 1
N int f_new(int x) { return x * 13 + (VER == 2 ? sink : 5); }   /* added in S, changes in C */
#endif
/* Identical bodies, folded by --icf=all in A, S and S2; in C twin_b changes, so the fold splits. */
N int twin_a(int x) { return x * 17 + 6; }
#if VER == 2
N int twin_b(int x) { return x * 17 + 6 + sink; }
#else
N int twin_b(int x) { return x * 17 + 6; }
#endif
/* A static helper whose name filters_2.c also has: two local functions of one name. This one changes S->C only. */
#if VER == 2
static N int helper(int x) { return x * 19 - sink; }
#else
static N int helper(int x) { return x * 19 + 7; }
#endif
int use1(int x) { return f_same(x) + f_ab(x) + f_both(x) + f_sc(x) + twin_a(x) + twin_b(x) + helper(x)
#if VER != 2
  + f_gone(x)
#endif
#if VER >= 1
  + f_new(x)
#endif
  ; }
const char *tag1(void) { return VER == 3 ? "build-s2!" : "build"; }
