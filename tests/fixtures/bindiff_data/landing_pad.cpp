// Catch blocks that read a table at an index less a constant, in an image
// that is not position independent, after code that bounds the index on
// another path: the compiler lays a catch right after a call that never
// returns, whose own path does not run on into it.
extern "C" {
extern const int lp_words[6], lp_before[4], lp_same[4];
// lp_before ends where lp_words starts.
__attribute__((section(".rodata.lp"))) const int lp_before[4] = {7, 8, 9, 10};
__attribute__((section(".rodata.lp"))) const int lp_words[6] = {3,
#ifdef EDIT
                                                               2,
#else
                                                               9,
#endif
                                                               4, 5, 6, 8};
__attribute__((section(".rodata.lp"))) const int lp_same[4] = {21, 22, 23, 24};
#define N __attribute__((noipa))
N void lp_throw(unsigned long i) {
  if (i > 2) throw 1;
}
[[noreturn]] N void lp_die(unsigned long i) {
  for (;;) asm volatile("pause" ::"r"(i));
}
// lp_catch(5) reads lp_words[1], from the catch of what lp_throw throws: i
// is masked on the way to the other throw alone.
N int lp_catch(unsigned long i) {
  try {
    lp_throw(i);
    i &= 3;
    throw (long)i;
  } catch (int) {
    return lp_words[i - 4];
  } catch (long) {
    return lp_before[i];
  }
}
// The same past a function that never returns, and a check in place of a
// mask: lp_check(5) reads lp_words[1] too.
N int lp_check(unsigned long i) {
  try {
    lp_throw(i);
  } catch (int) {
    return lp_words[i - 4];
  }
  if (i > 1) return 5;
  lp_die(i);
}
// Bounds the index in the catch itself.
N int lp_mask(unsigned long i) {
  try {
    lp_throw(i);
  } catch (int) {
    return lp_same[i & 3];
  }
  return 1;
}
}
int main(int c, char **) { return lp_catch(c + 4) * 16 + lp_check(c + 4) + lp_mask(c); }
