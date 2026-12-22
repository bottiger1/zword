/* jw_near jumps to jw_sink over jw_mid, which the edit (-DEDIT) makes longer
   than a jump of one byte reaches: the assembler then gives the same jump a
   distance of four bytes. Only jw_mid changes. */
#define N __attribute__((noinline, noclone))
int jw_state[64];
N static int jw_sink(int a) { __asm__ volatile("" ::: "memory"); return a * 91 ^ 6; }
N static int jw_mid(int a) {
  jw_state[1] = a;
#ifdef EDIT
  jw_state[2] = a * 3; jw_state[3] = a * 5; jw_state[4] = a * 7; jw_state[5] = a * 9;
  jw_state[6] = a * 11; jw_state[7] = a * 13; jw_state[8] = a * 15; jw_state[9] = a * 17;
  jw_state[10] = a * 19; jw_state[11] = a * 21; jw_state[12] = a * 23; jw_state[13] = a * 25;
#endif
  return a + 4;
}
N static int jw_near(int a, int b) {
  if (b == 9) return 2;
  return jw_sink(a - b);
}
int jw_main(int a, int b) { return jw_near(a, b) + jw_mid(b) + jw_sink(b); }
