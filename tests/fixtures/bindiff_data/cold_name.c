/* cold_name.c: gcc moves the rare path of cn_run to a .cold part, whose
   address then has the name of another function. EDIT changes that path
   (and the code equal to it), nothing in cn_run's own bytes.
   EMPTY: cn_empty has no code, so the part lies at its address.
   Else, linked by gold with --icf=all: the part is folded into cn_cold,
   the same code; with CALLED, into cn_called, which cn_user calls. */
extern int cn_data[64];
int cn_data[64];
#ifdef EDIT
#define V 8
#else
#define V 7
#endif
#define NI __attribute__((noinline, noclone, used))
#define COLD __attribute__((cold))

NI COLD void cn_sink(int x) { cn_data[x & 63]++; __asm__ volatile("" ::: "memory"); }
#if defined EMPTY
COLD void cn_empty(void) { __builtin_unreachable(); }
#elif defined CALLED
NI COLD int cn_called(void) { cn_sink(V); return -V; }
NI int cn_user(int a) { return cn_called() + a * 11; }
#else
NI COLD int cn_cold(void) { cn_sink(V); return -V; }
#endif
NI int cn_run(int a, int b) {
  if (__builtin_expect(a > 11, 0)) { cn_sink(V); return -V; }
  return a * 3 + (b ^ 9);
}
NI int cn_plain(int a, int b) { cn_data[7] = a; return a * 5 - (b | 6); }
