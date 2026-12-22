/* Two banks of table, counter, table, counter. The tables of bank B differ
 * from bank A's in entry 9 alone, past entry 4, which bb_four reads; the
 * counters start alike. `edit` moves the lookups and bb_bump to bank B;
 * bb_report goes on reading bank A's counter (its code gains a term), so
 * bb_bump counts in a variable bb_report does not read. */
#define TABLE static __attribute__((used, aligned(32))) unsigned char
#define COUNT static __attribute__((used)) int
TABLE bb_ta[28] = {3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3, 2, 3, 8, 4, 6, 2, 6, 4, 3, 3, 8, 3};
COUNT bb_na = 5;
TABLE bb_ua[28] = {2, 7, 1, 8, 2, 8, 1, 8, 2, 8, 4, 5, 9, 1, 4, 5, 2, 3, 5, 3, 6, 1, 2, 8, 7, 4, 7, 1};
COUNT bb_ma = 6;
TABLE bb_tb[28] = {3, 1, 4, 1, 5, 9, 2, 6, 5, 77, 5, 8, 9, 7, 9, 3, 2, 3, 8, 4, 6, 2, 6, 4, 3, 3, 8, 3};
COUNT bb_nb = 5;
TABLE bb_ub[28] = {2, 7, 1, 8, 2, 8, 1, 8, 2, 88, 4, 5, 9, 1, 4, 5, 2, 3, 5, 3, 6, 1, 2, 8, 7, 4, 7, 1};
COUNT bb_mb = 6;
#ifdef EDIT
#define T bb_tb
#define U bb_ub
#define N bb_nb
#else
#define T bb_ta
#define U bb_ua
#define N bb_na
#endif
int bb_look1(unsigned i) { return T[i % 28] + 1; }
int bb_look2(unsigned i) { return T[i % 28] * 7; }
int bb_four(void) { return T[4] - 3; }
int bb_look3(unsigned i) { return U[i % 28] - 9; }
int bb_look4(unsigned i) { return U[i % 28] * 5 + 2; }
int bb_five(void) { return U[4] ^ 3; }
int bb_bump(void) { return ++N; }
#ifdef EDIT
int bb_report(int k) { return bb_na * k + k * k * 11; }
#else
int bb_report(int k) { return bb_na * k; }
#endif
int bb_same(int k) { return k * 77; }
