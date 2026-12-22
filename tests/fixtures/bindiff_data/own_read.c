/* own_read.c: readers of the GOT slots (-fno-plt) of symbols the library
   defines and exports (own_read_def.c), in the forms GCC gives a slot that
   is an operand of the instruction that uses the address. The *_f readers
   use the function o_f or the variable o_n, the *_g readers o_g or o_m. */
extern int o_f(int), o_g(int), o_n, o_m;
struct pair { void *a, *b; };
extern void sink(int, int, int, int, int, int, void *) __attribute__((visibility("hidden")));
#define N __attribute__((noinline))
#define READERS(s, fn, var) \
  N int r_cmp_##s(void *p) { return p == (void *)fn; } \
  N void r_pair_##s(struct pair *p) { p->a = (void *)fn; p->b = (void *)fn; p[1].a = (void *)fn; p[1].b = 0; } \
  N void r_push_##s(void) { sink(1, 2, 3, 4, 5, 6, (void *)fn); } \
  N unsigned long r_and_##s(unsigned long x) { return x & (unsigned long)fn; } \
  N int r_test_##s(unsigned long x) { return (x & (unsigned long)fn) != 0; } \
  N unsigned r_low_##s(void) { return (unsigned)(unsigned long)fn; } \
  N int r_cmpd_##s(int *p) { return p == &var; } \
  N long r_subd_##s(char *p) { return p - (char *)&var; } \
  N void *r_addd_##s(long i) { return (char *)&var + i; } \
  N void r_paird_##s(struct pair *p) { p->a = &var; p->b = &var; }
READERS(f, o_f, o_n)
READERS(g, o_g, o_m)
/* movq and movhps: two slots into one register. */
N void r_two_f(struct pair *p) { p->a = (void *)o_f; p->b = (void *)o_g; }
N void r_twod_f(struct pair *p) { p->a = &o_n; p->b = &o_m; }
