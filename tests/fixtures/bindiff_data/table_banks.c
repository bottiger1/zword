/* Two banks of a table, a counter and a table, each as long. The tables of
 * the second bank differ from the first's in the tenth element alone, past
 * the one fourth() and peek_fourth() read; the counters start alike. EDIT
 * moves all functions to the second bank, while total still points to the
 * first bank's counter: bump() counts in another variable. */
#define API __attribute__((visibility("default"), noinline))
#define STATIC static __attribute__((used))
#define TABLE __attribute__((aligned(32))) unsigned char
STATIC TABLE first_a[28] = {3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7,
                            9, 3, 2, 3, 8, 4, 6, 2, 6, 4, 3, 3, 8, 3};
STATIC int count_a = 5;
STATIC TABLE other_a[28] = {2, 7, 1, 8, 2, 8, 1, 8, 2, 8, 4, 5, 9, 1,
                            4, 5, 2, 3, 5, 3, 6, 1, 2, 8, 7, 4, 7, 1};
STATIC int spare_a = 6;
STATIC TABLE first_b[28] = {3, 1, 4, 1, 5, 9, 2, 6, 5, 77, 5, 8, 9, 7,
                            9, 3, 2, 3, 8, 4, 6, 2, 6, 4, 3, 3, 8, 3};
STATIC int count_b = 5;
STATIC TABLE other_b[28] = {2, 7, 1, 8, 2, 8, 1, 8, 2, 88, 4, 5, 9, 1,
                            4, 5, 2, 3, 5, 3, 6, 1, 2, 8, 7, 4, 7, 1};
STATIC int spare_b = 6;
#ifdef EDIT
#define first first_b
#define other other_b
#define count count_b
#else
#define first first_a
#define other other_a
#define count count_a
#endif
API int look(unsigned at) { return first[at % 28] + 1; }
API int look_seven(unsigned at) { return first[at % 28] * 7; }
API int fourth(void) { return first[4] - 3; }
API int peek(unsigned at) { return other[at % 28] - 9; }
API int peek_five(unsigned at) { return other[at % 28] * 5 + 2; }
API int peek_fourth(void) { return other[4] ^ 3; }
API int bump(void) { return ++count; }
int *const total = &count_a;
