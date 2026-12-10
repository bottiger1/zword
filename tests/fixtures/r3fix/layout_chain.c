/* g ends only because the layout says so: it calls h, which returns, and
   then reaches __builtin_unreachable(); c calls g, which rests on that. */
#define N __attribute__((noinline))
volatile int vv;
N void h(int x) { vv = x; }
N void g(int x) { h(x); __builtin_unreachable(); }
N int c(int x) { if (x > 3) { g(x); __builtin_unreachable(); } return x + 1; }
N int c2(int x) { if (x > 3) { c(x + 10); __builtin_unreachable(); } return x + 2; }
N int d(int x) { return x * 3; }
