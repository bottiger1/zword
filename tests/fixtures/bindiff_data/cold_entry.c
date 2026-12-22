/* Ways into a cold part that look like a tail call, and one tail call that is
   one. The entry block of ce2_wait and ce2_flags is hot, since it holds
   volatile code, and all that follows is a cold loop, so each ends in an
   unconditional jump to its part: ce2_wait without any branch or call before
   it, ce2_flags right behind a pop. ce2_framed keeps a frame pointer, drops
   its frame with leave and tail-calls ce2_leaf. The edit (-DEDIT) changes
   both parts and ce2_leaf. */
#define N __attribute__((noinline, noclone))
#ifdef EDIT
#define K 8
#else
#define K 7
#endif
#define BARRIER() __asm__ volatile("" ::: "memory")
int ce2_log[8];
volatile int ce2_status;
N __attribute__((cold)) void ce2_warn(int x) { ce2_log[x & 7]++; BARRIER(); }
N int ce2_leaf(int a) { BARRIER(); return a * 91 ^ K; }
N int ce2_wait(int a) {
  ce2_log[0] = a;
  BARRIER();
  do {
    ce2_warn(K);
  } while (ce2_status & a);
  return -K;
}
N int ce2_flags(int a) {
  ce2_log[1] = a * 3;
  BARRIER();
  unsigned long long flags = __builtin_ia32_readeflags_u64();
  do {
    ce2_warn(K + 16);
  } while (ce2_status & flags);
  return -K * 3;
}
N __attribute__((optimize("no-omit-frame-pointer"))) int ce2_framed(int a, int b) {
  volatile int room[64];
  if (b == 5) return 6;
  room[a & 63] = b;
  return ce2_leaf(room[b & 63]);
}
int ce2_main(int a, int b) {
  return ce2_wait(a) + ce2_flags(a) + ce2_framed(a, b) + ce2_leaf(b);
}
