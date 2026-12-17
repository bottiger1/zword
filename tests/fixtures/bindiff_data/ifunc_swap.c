/* Two local indirect functions, both called in both builds. EDIT=2 swaps
 * their resolvers: each stub keeps its place and bytes, but the slot it
 * jumps through is now filled by the other resolver, so ia returns
 * v + 201 rather than v + 101. EDIT=3 keeps the resolvers and changes ic
 * only. */
static int ri(int v) { return v + 100; }
static int rj(int v) { return v + 200; }
static void *res_i(void) { return (void *)ri; }
static void *res_j(void) { return (void *)rj; }
#if EDIT == 2
static int y_i(int) __attribute__((ifunc("res_j")));
static int y_j(int) __attribute__((ifunc("res_i")));
#else
static int y_i(int) __attribute__((ifunc("res_i")));
static int y_j(int) __attribute__((ifunc("res_j")));
#endif
int ia(int v) { return y_i(v) + 1; }
int ib(int v) { return y_j(v) + 2; }
#if EDIT == 3
int ic(int v) { return v * 7; }
#else
int ic(int v) { return v * 5; }
#endif
