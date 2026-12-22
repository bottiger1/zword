/* own_got.c: calls and reads, through the GOT (-fno-plt), of symbols the
   library defines and exports (own_got_def.c): c_f calls o_f, c_g calls
   o_g, c_r takes the address of o_f, and c_n reads the variable o_n. */
extern int o_f(int);
extern int o_g(int);
extern int o_n;
__attribute__((noinline)) int c_f(int x) { return o_f(x) + o_f(x + 1) * 3; }
__attribute__((noinline)) int c_g(int x) { return o_g(x) - o_g(x - 1) * 5; }
__attribute__((noinline)) void *c_r(void) { return (void *)o_f; }
__attribute__((noinline)) int c_n(void) { return o_n * 7; }
