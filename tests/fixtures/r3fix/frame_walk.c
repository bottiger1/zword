// A pointer into a frame array walked down in a loop. Defined C for
// n <= 5 (wd) and n <= 5 + (k & 3) (wdk); with n large enough the loop
// writes a[0], so each returns 0 or 7. frame_walk_up.s holds wu, the same
// walk upward from &a[3], which never writes a[0] and returns 7.
#define N __attribute__((noinline))
N int wd(unsigned n) { int a[8]; a[0] = 7; a[4] = 1; int *p = &a[4]; while (n--) { *p = 0; p--; } return a[0]; }
N int wdk(unsigned n, unsigned k) { int a[8]; a[0] = 7; a[7] = 1; int *p = &a[4 + (k & 3)]; while (n--) { *p = 0; p--; } return a[0]; }
