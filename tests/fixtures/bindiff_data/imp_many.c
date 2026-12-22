// Copies whose order in the image follows the version of their names (GNU ld
// hashes the name with the version): where one ends, another starts in one
// build and none in the other.
#define FN __attribute__((noinline, noclone))
#define USE(t) \
  extern int e_##t[16]; \
  FN int sum_##t(const int *p) { int s = 1; while (p != e_##t + 16) s = s * 3 + *p++; return s; } \
  FN int all_##t(void) { int s = 1; for (int i = 15; i >= 0; i--) s = s * 3 + e_##t[i]; return s; } \
  FN int tot_##t(void) { int s = 0; for (int i = 0; i < 16; i++) s += e_##t[i]; return s; }
USE(first) USE(second) USE(third) USE(fourth) USE(fifth)
#define RUN(t) sum_##t(e_##t); all_##t(); tot_##t();
void _start(void) { for (;;) { RUN(first) RUN(second) RUN(third) RUN(fourth) RUN(fifth) } }
