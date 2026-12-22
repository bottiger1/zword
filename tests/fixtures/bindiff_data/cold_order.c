/* Jumps the order of the unwind table tells apart: gcc puts the FDE of the
   part it moves out of a function right behind the function's. The edit
   (-DEDIT) changes ct_far and ct_near, functions others tail-call, and the
   cold part of ct_wait.
   ct_past_far's jump goes past the FDE of ct_mid, ct_past_near's to the
   function right before it, which never goes to ct_past_near. ct_wait enters
   its cold part, whose FDE is the next one, with no test before it. */
#define N __attribute__((noinline, noclone, noipa))
#define barrier() __asm__ volatile("" ::: "memory")
#ifdef EDIT
#define K 8
#else
#define K 7
#endif
int ct_log[64];
volatile int ct_more;
N __attribute__((cold)) void ct_warn(int x) { ct_log[x & 63]++; barrier(); }
N int ct_far(int a) { barrier(); return (a * 91 ^ K) + (a >> 3); }
N int ct_mid(int a) { barrier(); return (a * 5 ^ a >> 2) * 77 - (a & 12); }
N int ct_past_far(int a) { return ct_far((a * 7 ^ a >> 4) + (a | 9)); }
N int ct_near(int a) { barrier(); return (a * 13 + K) ^ (a >> 5) * 3; }
N int ct_past_near(int a) { return ct_near((a - 3) * 21 ^ (a & 6)); }
N int ct_wait(int a) {
  ct_log[0] = a;
  barrier();
  do { ct_warn(K); } while (ct_more & a);
  return -K;
}
int ct_main(int c) {
  return ct_past_far(c) + ct_past_near(c) + ct_mid(c) + ct_wait(c);
}
