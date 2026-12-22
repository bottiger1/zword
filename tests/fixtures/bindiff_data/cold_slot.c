/* gcc writes `goto *p` with a static p as `jmp *slot(%rip)`, the same bytes
   as a tail call through an import slot. cs_run enters its cold part by that
   jump alone (cs_labels keeps the label's address in data), and the part
   jumps back to the first instruction of cs_run. The edit (-DEDIT) changes
   cs_run's first part: the cold part, the same bytes, runs changed code. */
#define N __attribute__((noinline, noclone, noipa))
#define barrier() __asm__ volatile("" ::: "memory")
#ifdef EDIT
#define K 8
#else
#define K 7
#endif
int cs_log[64];
volatile int cs_more;
static inline __attribute__((cold)) void cs_warn(int x) {
  cs_log[x & 63]++;
  cs_log[60] ^= cs_more * 3;
  cs_log[61] += cs_more * 5;
  barrier();
}
N int cs_before(int a) { barrier(); return a * 31 ^ cs_log[2]; }
N int cs_run(int a) {
  static void *const cs_labels[] = {&&hot, &&rare};
  static void *next = (void *)&&hot;
  __asm__ volatile("" ::"m"(cs_labels));
top:
  cs_log[3] += K;
  cs_log[4] ^= cs_more * 3;
  cs_log[5] += cs_more * 5;
  cs_log[6] -= cs_more * 7;
  cs_log[7] |= cs_more;
  cs_log[8] ^= cs_more * 9;
  cs_log[9] += cs_more * 11;
  barrier();
  goto *next;
hot:
  cs_log[1] = a;
  barrier();
  return a * 3;
rare:
  __attribute__((cold));
  cs_warn(7);
  cs_log[2] += 7;
  next = cs_labels[0];
  barrier();
  a = cs_more;
  goto top;
}
N int cs_after(int a) { barrier(); return a * 33 ^ cs_log[2]; }
int cs_main(int c) { return cs_before(c) + cs_run(c) + cs_after(c); }
