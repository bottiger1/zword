/* jt_near and jt_far are the same code but for the table they read and the
   distance of their jump to jt_sink: one byte and four. The edit (-DEDIT)
   changes both tables, so both functions change, and where no symbol names
   them the distances still say which is which. */
#define N __attribute__((noinline, noclone))
#ifdef EDIT
#define K 8
#else
#define K 7
#endif
int jt_state[16];
const int jt_low[4] = {K, 3 * K, 5, 9}, jt_high[4] = {11 * K, 13, 17 * K, 19};
N int jt_sink(int a) { __asm__ volatile("" ::: "memory"); return a * 91 ^ 6; }
#define TWIN(name, table) \
  N int name(int a, int b) { \
    if (b == 9) return 2; \
    return jt_sink(table[a & 3] - b); \
  }
TWIN(jt_near, jt_low)
N int jt_pad(int a) {
  jt_state[2] = a * 3; jt_state[3] = a * 5; jt_state[4] = a * 7;
  jt_state[5] = a * 9; jt_state[6] = a * 11; jt_state[7] = a * 13;
  jt_state[8] = a * 15; jt_state[9] = a * 17; jt_state[10] = a * 19;
  return a + 4;
}
TWIN(jt_far, jt_high)
int jt_main(int a, int b) { return jt_near(a, b) + jt_far(a, b) + jt_pad(b); }
