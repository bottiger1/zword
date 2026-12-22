/* Two functions whose cold parts are equal. A linker that folds equal code
   keeps that of ct_one, and ct_two jumps there, past the FDE of ct_mid. The
   edit (-DEDIT) changes the parts, so ct_two too. With -Ttext lld lays the
   image out as GNU ld does. */
#define N __attribute__((noinline, noclone))
#define barrier() __asm__ volatile("" ::: "memory")
#ifdef EDIT
#define K 8
#else
#define K 7
#endif
int ct_log[64];
volatile int ct_more;
N __attribute__((cold)) void ct_warn(int x) { ct_log[x & 63]++; barrier(); }
N int ct_one(int a) {
  ct_log[0] = a;
  barrier();
  do { ct_warn(K); } while (ct_more & a);
  return -K;
}
N int ct_mid(int a) { barrier(); return a * 77 ^ ct_log[4]; }
N int ct_two(int a) {
  ct_log[5] = a * 3;
  ct_log[6] = a;
  barrier();
  do { ct_warn(K); } while (ct_more & a);
  return -K;
}
N int ct_last(int a) { barrier(); return a * 79 ^ ct_log[4]; }
int ct_main(int c) { return ct_two(c) + ct_one(c) + ct_mid(c) + ct_last(c); }
