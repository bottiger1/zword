/* own_resolver.c: r_get is an indirect function, r_pick its resolver. r_call
   and r_cond call r_get (EDIT=1), or r_pick itself (EDIT=2), which returns
   the address of the implementation instead of running it. */
int r_sel;
static void *one(void) { return (void *)5; }
static void *two(void) { return (void *)6; }
void *r_pick(void) { return r_sel ? (void *)one : (void *)two; }
void *r_get(void) __attribute__((ifunc("r_pick")));
#if EDIT == 2
#define G r_pick
#else
#define G r_get
#endif
#define N __attribute__((noinline))
N long r_call(long x) { return (long)G() + x; }
N long r_cond(long x) { if (x > 3) return (long)G() * x; return x; }
