/* The object that keeps its local symbols, cx_other.cold among them (see
   cold_mixed_a.c). */
#define N __attribute__((noinline, noclone))
int cx_state[16];
extern int cx_switch(int, int);
N __attribute__((cold)) void cx_die(int x) { cx_state[x & 15]++; __asm__ volatile("" ::: "memory"); }
N int cx_other(int a, int b) {
  if (__builtin_expect(a > 9, 0)) { cx_die(33); return b; }
  return a + b;
}
int cx_main(int a, int b) { return cx_switch(a, b) + cx_other(a, b); }
