/* data_limit.c: a 64 KB table with 4200 pointers into its middle, 256 MB if
   the table is read once for each; and an object on either side of it, that
   a function reads the first number of and another object points
   to. EDIT 2 changes their second numbers. */
#define N __attribute__((noinline))
#define HIDDEN __attribute__((visibility("hidden")))
typedef long long L;
struct pair { L first, second; };
struct to { const struct pair *at; };
extern HIDDEN const struct pair low, high;
extern HIDDEN const int table[1 << 14];
extern HIDDEN const struct to to_low, to_high;
extern HIDDEN const int *const inner[4200];
const struct pair low = { 5, EDIT == 2 ? 77 : 6 };
const int table[1 << 14] = { 1, 2, 3 };
const struct pair high = { 5, EDIT == 2 ? 88 : 9 };
#define P(i) &table[(i) + 1],
#define P5(i) P(i) P((i) + 1) P((i) + 2) P((i) + 3) P((i) + 4)
#define P25(i) P5(i) P5((i) + 5) P5((i) + 10) P5((i) + 15) P5((i) + 20)
#define P100(i) P25(i) P25((i) + 25) P25((i) + 50) P25((i) + 75)
#define P700(i) P100(i) P100((i) + 100) P100((i) + 200) P100((i) + 300) \
  P100((i) + 400) P100((i) + 500) P100((i) + 600)
const struct to to_low = { &low };
const int *const inner[4200] = {
  P700(0) P700(700) P700(1400) P700(2100) P700(2800) P700(3500)
};
const struct to to_high = { &high };
N L t_low(void) { return *(const volatile L *)&low.first; }
N L t_high(void) { return *(const volatile L *)&high.first; }
N const void *t_to_low(void) { return &to_low; }
N const void *t_to_high(void) { return &to_high; }
N int t_table(int i) { return *inner[i]; }
