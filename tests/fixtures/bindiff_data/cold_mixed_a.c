/* One object of an image, stripped of its local symbols before the link; the
   other one, cold_mixed_b.c, keeps them. cx_none is a cold function without
   code, so its name lies on the cold part of cx_switch, which only the jump
   table of its switch enters and whose own name is gone. The edit (-DEDIT)
   changes that part. */
#define N __attribute__((noinline, noclone))
#ifdef EDIT
#define K 8
#else
#define K 7
#endif
extern int cx_state[16];
extern void cx_die(int) __attribute__((cold));
__attribute__((cold)) void cx_none(void) { __builtin_unreachable(); }
N int cx_switch(int a, int b) {
  switch (a) {
  case 1: cx_state[3] = b; return 1;
  case 2: goto bad;
  case 3: cx_state[5] = b; return b;
  case 4: cx_state[6] = b * 7; return 2;
  case 5: cx_state[7] = b * 9; return 5;
  case 6: cx_state[8] = b * 11; return 8;
  case 7: goto bad;
  }
  return a * 3 + (b ^ 9);
bad: __attribute__((cold));
  cx_die(K);
  cx_state[1] = K;
  return -K;
}
