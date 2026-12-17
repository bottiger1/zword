/* See unit_twin_a.c. */
#define N __attribute__((noinline))
static long state;
static N void helper(long v) { state = v + 1; }
long kb(long v) { helper(v * 9); return 2; }
long rb(void) { return state; }
#if EDIT == 2
long use(long v) { helper(v); return 5; }
#endif
