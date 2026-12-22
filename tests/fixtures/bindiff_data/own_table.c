/* own_table.c: a table of functions and one of numbers that the library
   exports and its own code reaches through the GOT (-fno-plt). Another
   module may have either in its place. EDIT changes ot_ops[5] and
   ot_ints[2]. */
#define N __attribute__((noipa))
N int ot_f0(int x) { return x + 1; }
N int ot_f1(int x) { return x * 3; }
N int ot_f2(int x) { return x ^ 5; }
N int ot_f3(int x) { return x - 7; }
N int ot_f4(int x) { return x * x; }
N int ot_f5(int x) { return x / 3; }
#ifdef EDIT
#define FIFTH ot_f0
#define SECOND 33
#else
#define FIFTH ot_f5
#define SECOND 3
#endif
extern int (*const ot_ops[8])(int);
extern const int ot_ints[8];
/* Calls one of the first four, by a tail call: a jump through the table. */
N int ot_low(unsigned i, int x) {
  if (i > 3) return 0;
  return ot_ops[i](x);
}
/* Calls any of the eight. */
N int ot_any(unsigned i, int x) { return ot_ops[i & 7](x) + 1; }
/* Both, in one function: the check is of the tail call alone. */
N int ot_both(unsigned i, unsigned j, int x) {
  x = ot_ops[j & 7](x) + 1;
  if (i > 3) return 0;
  return ot_ops[i](x);
}
/* Reads at an index: less a constant, and one the code bounds. */
N int ot_less(long i) { return ot_ints[i - 2] * 5; }
N int ot_mask(unsigned i) { return ot_ints[i & 3] * 9; }
/* Neither table. */
N int ot_none(int x) { return ot_f4(x) - 11; }
int (*const ot_ops[8])(int) = {ot_f0, ot_f1, ot_f2, ot_f3, ot_f4, FIFTH, ot_f1, ot_f2};
const int ot_ints[8] = {1, 2, SECOND, 4, 5, 6, 7, 8};
