/* Cold parts of functions that keep no frame, which a conditional jump does
   not enter: gcc tests the cases of cj_base one after another, so the code
   that falls past the last test reaches the default by an unconditional
   jump; cj_table reaches its rare cases through a jump table alone. The edit
   (-DEDIT) changes both parts, and cj_leaf, which cj_tail, cj_frame and
   cj_maybe tail-call by the same kind of jump. With -DFOLD the part of
   cj_base is the same code as the function cj_zero, which cj_main calls. */
#define N __attribute__((noinline, noclone))
#define COLD N __attribute__((cold))
#ifdef EDIT
#define K 8
#else
#define K 7
#endif
int cj_log[8], cj_state[8];
COLD void cj_note(int x) { cj_log[x & 7]++; __asm__ volatile("" ::: "memory"); }
COLD int cj_zero(void) { cj_note(K); return -K; }
N int cj_leaf(int a) { __asm__ volatile("" ::: "memory"); return a * 91 ^ K; }
__attribute__((noipa)) int cj_opaque(int a) { __asm__ volatile("" ::: "memory"); return a * 13 + 5; }
N int cj_base(int a, int b) {
  if (a == 255) return 0;
  switch (a & 0x70) {
  case 0x00: case 0x10: case 0x50: return 0;
  case 0x20: return cj_state[1] + b;
  case 0x30: return cj_state[2] - b;
  case 0x40: return cj_state[3];
  default: goto bad;
  }
bad: __attribute__((cold));
  cj_note(K);
  return -K;
}
N int cj_calm(int a, int b) {
  switch (a & 0x70) {
  case 0x00: case 0x10: case 0x50: return 1;
  case 0x20: return cj_state[4] + b * 3;
  case 0x30: return cj_state[5] - b * 5;
  case 0x40: return cj_state[6];
  default: goto bad;
  }
bad: __attribute__((cold));
  cj_note(3);
  return -3;
}
N int cj_table(int a, int b) {
  switch (a) {
  case 1: cj_state[3] = b; return 1;
  case 2: goto bad;
  case 3: cj_state[5] = b; return b;
  case 4: cj_state[6] = b * 7; return 2;
  case 5: cj_state[7] = b * 9; return 5;
  case 6: cj_state[2] = b * 11; return 8;
  case 7: goto bad;
  }
  return a * 3 + (b ^ 9);
bad: __attribute__((cold));
  cj_note(K + 16);
  return -K;
}
N int cj_tail(int a) { return cj_leaf(a + 1); }
N int cj_frame(int a, int b) {
  if (b == 5) return 6;
  return cj_leaf(cj_opaque(b) + a);
}
N int cj_maybe(int a, int b) {
  if (b == 9) return 2;
  return cj_leaf(a - b);
}
int cj_main(int a, int b) {
  return cj_base(a, b) + cj_calm(a, b) + cj_table(a, b) + cj_tail(a)
    + cj_frame(a, b) + cj_maybe(a, b) + cj_opaque(b)
#ifdef FOLD
    + cj_zero()
#endif
    ;
}
