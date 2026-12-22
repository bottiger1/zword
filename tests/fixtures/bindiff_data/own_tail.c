/* own_tail.c: jumps through the GOT slots (-fno-plt) of o_f and o_g of
   own_read_def.c, and comparisons with their addresses. */
extern int o_f(int), o_g(int), o_n, o_m;
#define N __attribute__((noinline))
N int t_cond(int x) { if (x > 3) return o_f(x); return o_g(x); }
N int t_cmpf(void *p) { return p == (void *)o_f; }
N int t_cmpg(void *p) { return p == (void *)o_g; }
N int t_cmpn(int *p) { return p == &o_n; }
N int t_cmpm(int *p) { return p == &o_m; }
N int t_switch(unsigned x, void *p) {
  switch (x) {
  case 0: return o_f(1);
  case 1: return p == (void *)o_f;
  case 2: return o_n;
  case 3: return o_m;
  case 4: return o_g(4);
  case 5: return -9;
  default: return 0;
  }
}
