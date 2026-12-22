/* indirect.c: n_get is an indirect function, n_pick its resolver. The n_*
   users refer to G, which is n_get in build 1.
   2: G is n_pick itself, which returns the address of the implementation
      that n_get runs.
   3: n_shared calls n_two, another indirect function that n_pick resolves,
      in place of n_get; n_wrapped calls w_two in place of w_one.
      n_pointer calls through another pointer that starts as n_get.
   4: n_get is an ordinary function.
   5: n_pick returns another implementation.
   6: only n_other differs. */
#define N __attribute__((noinline))
int n_sel;
static N long one(long x) { return x + 5; }
static N long two(long x) { return x * 6; }
static N long three(long x) { return x - 77; }
long (*n_pick(void))(long) {
#if EDIT == 5
  return n_sel ? one : three;
#else
  return n_sel ? one : two;
#endif
}
#if EDIT == 4
N long n_get(long x) { return x * 9 + 1; }
#else
long n_get(long) __attribute__((ifunc("n_pick")));
#endif
long n_two(long) __attribute__((ifunc("n_pick")));
#if EDIT == 2
#define G ((long (*)(long))(void *)n_pick)
#else
#define G n_get
#endif
N long n_call(long x) { return G(x) + x; }
N long n_tail(long x) { return G(x); }
N long n_cond(long x) { if (x > 3) return G(x); return x; }
N int n_cmp(void *p) { return p == (void *)G; }
N void n_store(void **p) { p[1] = (void *)G; p[0] = (void *)G; }
static long (*const volatile tab[2])(long) = { G, one };
N long n_table(long i) { return tab[1](i) + tab[0](i); }
/* Users no build but 4 (n_get itself) changes. */
N long k_call(long x) { return n_get(x) * 3; }
N long k_two(long x) { return n_two(x) * 5; }
N void *k_pick(void) { return (char *)n_pick() + 5; }
#if EDIT == 3
N long n_shared(long x) { return n_two(x) * 11; }
#else
N long n_shared(long x) { return n_get(x) * 11; }
#endif
/* Without a PLT each is a jump through n_get's slot, after its argument. */
N long w_one(long x) { return n_get(1); }
N long w_two(long x) { return n_get(2); }
#if EDIT == 3
N long n_wrapped(long x) { return w_two(x) + 3; }
#else
N long n_wrapped(long x) { return w_one(x) + 3; }
#endif
/* Pointers a program may change: which one is read decides the callee. */
long (*n_first)(long) = n_get, (*n_second)(long) = n_get;
#if EDIT == 3
N long n_pointer(long x) { return n_second(x) + 1; }
#else
N long n_pointer(long x) { return n_first(x) + 1; }
#endif
N void n_set(void *a, void *b) { n_first = (long (*)(long))a; n_second = (long (*)(long))b; }
#if EDIT == 6
N long n_other(long x) { return one(x) * 13 + three(x); }
#else
N long n_other(long x) { return one(x) * 12 + three(x); }
#endif
#ifdef EXE
void _start(void) {
  void *b[2];
  n_store(b);
  n_sel = n_call(1) + n_tail(2) + n_cond(4) + n_cmp(b) + n_table(1) +
          k_call(5) + k_two(5) + (long)k_pick() + n_shared(1) + n_wrapped(9) +
          w_two(3) + n_pointer(7) + n_other(6);
  n_set(b[0], b[1]);
  for (;;);
}
#endif
