/* Tables more than one function reads, in an image that is not position
 * independent: what one reader's range check admits says nothing of what
 * the others read. */
#define N __attribute__((noipa))
N int f0(int x) { return x + 1; }
N int f1(int x) { return x * 3; }
N int f2(int x) { return x ^ 5; }
N int f3(int x) { return x - 7; }
N int f4(int x) { return x * x; }
N int f5(int x) { return x / 3; }
#ifdef EDIT
#define FIFTH f0
#else
#define FIFTH f5
#endif
int (*const st_ops[8])(int) = {f0, f1, f2, f3, f4, FIFTH, f1, f2};
/* Calls one of the first four, by a tail call: a jump through the table. */
N int st_low(unsigned i, int x) {
  if (i > 3) return 0;
  return st_ops[i](x);
}
/* Calls any of the eight. */
N int st_any(unsigned i, int x) { return st_ops[i & 7](x) + 1; }
/* Both, in one function: the check is of the tail call alone. */
N int st_both(unsigned i, unsigned j, int x) {
  x = st_ops[j & 7](x) + 1;
  if (i > 3) return 0;
  return st_ops[i](x);
}
void _start(void) {
  st_low(1, 2);
  st_any(5, 2);
  st_both(1, 5, 2);
  for (;;) {}
}
