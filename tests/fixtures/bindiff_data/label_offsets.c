/* Arrays of label offsets, as the GCC manual has them for a computed goto:
 * the source's own data, which code may read past what one goto's range
 * check admits. */
#define N __attribute__((noipa))
N int lo_a(int x) { return x + 1; }
N int lo_b(int x) { return x * 3; }
N int lo_c(int x) { return x ^ 9; }
N int lo_d(int x) { return x - 4; }
/* The first goto is checked, the later ones are not. */
N int lo_run(const unsigned char *p, unsigned op, int a) {
  static const int off[8] = {&&l0 - &&l0, &&l1 - &&l0, &&l2 - &&l0, &&l3 - &&l0, &&l4 - &&l0,
#ifdef EDIT
                             &&l6 - &&l0, &&l5 - &&l0,
#else
                             &&l5 - &&l0, &&l6 - &&l0,
#endif
                             &&l7 - &&l0};
#define NEXT goto *(&&l0 + off[*p++])
  if (op > 3) return -1;
  goto *(&&l0 + off[op]);
l0: a = lo_a(a); NEXT;
l1: a = lo_b(a) + 1; NEXT;
l2: a = lo_c(a) * 2; NEXT;
l3: a = lo_d(a) - 3; NEXT;
l4: a ^= 0x55; NEXT;
l5: a *= 7; NEXT;
l6: a /= 5; NEXT;
l7: return a;
}
/* A checked goto, and the array read as data. */
N int lo_read(unsigned op, unsigned y, int a) {
  static const int off[8] = {&&l0 - &&l0, &&l1 - &&l0, &&l2 - &&l0, &&l3 - &&l0, &&l0 - &&l0, &&l1 - &&l0,
#ifdef EDIT
                             &&l3 - &&l0, &&l2 - &&l0
#else
                             &&l2 - &&l0, &&l3 - &&l0
#endif
  };
  int k = off[y & 7];
  if (op > 3) return -1;
  goto *(&&l0 + off[op]);
l0: return lo_a(a) + k;
l1: return lo_b(a) * k;
l2: return lo_c(a) - k;
l3: return lo_d(a) ^ k;
}
/* A switch, whose table the compiler writes: no other code reads it. */
N int lo_switch(unsigned op, int a) {
  switch (op) {
  case 0: return lo_a(a) * 2;
  case 1: return lo_b(a) + 5;
  case 2: return lo_c(a) - 6;
  case 3: return lo_d(a) ^ 7;
  case 4: return lo_a(a) + 8;
  case 5: return lo_b(a) * 9;
  }
  return a;
}
int main(int c, char **v) {
  static const unsigned char prog[] = {5, 6, 7};
  (void)v;
  return lo_run(prog, 0, c) + lo_read(1, 6, c) + lo_switch(c, c);
}
