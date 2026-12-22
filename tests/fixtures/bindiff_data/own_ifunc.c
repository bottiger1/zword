/* own_ifunc.c: an indirect function the library exports, i_f, and its
   users: i_call calls it, i_cmp compares its address, i_tail jumps to it.
   i_other calls o_g, which no build changes. */
static int impl(int x) { return x * 3; }
static void *pick(void) { return (void *)impl; }
int i_f(int) __attribute__((ifunc("pick")));
int o_g(int x) { return x * 7 + 2; }
#define N __attribute__((noinline))
N int i_call(int x) { return i_f(x) + i_f(x + 1) * 3; }
N int i_cmp(void *p) { return p == (void *)i_f; }
N int i_tail(int x) { return i_f(x + 5); }
N int i_other(int x) { return o_g(x) - o_g(x - 1) * 5; }
