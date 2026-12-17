/* Lazy PLT entries of functions the library defines and exports: its own
   calls go through the PLT, since another module may interpose them. f
   calls d_a in both builds; g calls d_b in build 1 and d_c in build 2. */
__attribute__((noinline)) int d_a(int x) { return x * 3 + 1; }
__attribute__((noinline)) int d_b(int x) { return x * 5 - 2; }
__attribute__((noinline)) int d_c(int x) { return x * 7 ^ 4; }
int f(int x) { return d_a(x) + 1; }
#if EDIT == 1
int g(int x) { return d_b(x) - 1; }
#else
int g(int x) { return d_c(x) - 1; }
#endif
