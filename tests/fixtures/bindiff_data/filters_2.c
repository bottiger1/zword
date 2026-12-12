/* Diffs filtered by other diffs and by names, unit 2: another static helper of
 * the same name (see filters_1.c), which changes A->S only. */
#define N __attribute__((noinline))
#if VER == 0
static N int helper(int x) { return x * 23 + 1; }
#else
static N int helper(int x) { return x * 23 + 8; }
#endif
int use2(int x) { return helper(x) + 1; }
int main(int c, char **v) { extern int use1(int); return use1(c) + use2(c); }
