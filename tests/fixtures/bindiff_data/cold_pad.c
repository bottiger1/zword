/* gold puts zeros, not nops, behind the last cold part. The edit (-DEDIT)
   adds a function with a cold part of its own, so that cp_last's part is the
   last one in the old build only; cp_first and cp_last do not change. */
#define N __attribute__((noinline, noclone))
#define COLD N __attribute__((cold))
int cp_log[8];
COLD void cp_note(int x) { cp_log[x & 7]++; __asm__ volatile("" ::: "memory"); }
N int cp_first(int a, int b) {
  if (__builtin_expect(a > 11, 0)) { cp_note(3); return -3; }
  return a * 3 + (b ^ 9);
}
N int cp_last(int a, int b) {
  if (__builtin_expect(a > 11, 0)) { cp_note(5); return b; }
  return a * 5 + (b ^ 19);
}
#ifdef EDIT
N int cp_added(int a, int b) {
  if (__builtin_expect(a > 21, 0)) { cp_note(9); cp_log[5] = a; return -9; }
  return a * 11 + (b ^ 39);
}
#else
#define cp_added(a, b) 0
#endif
int cp_main(int a, int b) { return cp_first(a, b) + cp_last(a, b) + cp_added(a, b); }
