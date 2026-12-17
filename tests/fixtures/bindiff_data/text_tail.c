/* Builds of a library whose read-only tables begin with bytes that read
 * as text and a NUL. Code reads them as tables: tt_get and tt_pick by
 * index from the address it takes, tt_a, tt_b and tt_c by passing the
 * address to tt_sum.
 *   EDIT_base: the base build.
 *   EDIT_next: a later element of each table changes, and so does the
 *              element after a table whose first element alone reads as
 *              text; the strings tt_name returns stay. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport) __declspec(noinline)
#else
#define EXPORT __attribute__((noinline))
#endif
#ifdef EDIT_next
#define LAST 81
#define AFTER 1
#define PICK 'q'
#else
#define LAST 80
#define AFTER 0
#define PICK 'x'
#endif
static const int tt_short[8] = {65, 20, 30, 40, 50, 60, 70, LAST};
static const int tt_index[8] = {65, 21, 31, 41, 51, 61, 71, LAST};
static const unsigned tt_long[4] = {0x44434241u, 0x45u, 7u, LAST};
static const int tt_pair[2] = {66, AFTER};
static const int tt_next[2] = {5, 6};
static const char tt_chars[4] = {'0', 0, PICK, 'y'};

EXPORT int tt_sum(const int *t, int n) {
    int s = 0;
    for (int i = 0; i < n; i++)
        s += t[i] * (i + 1);
    return s;
}
EXPORT int tt_a(void) { return tt_sum(tt_short, 8); }
EXPORT int tt_b(void) { return tt_sum((const int *)tt_long, 4); }
EXPORT int tt_c(void) { return tt_sum(tt_pair, 2) + tt_sum(tt_next, 2); }
EXPORT int tt_get(int i) { return tt_index[i & 7]; }
EXPORT char tt_pick(int i) { return tt_chars[i & 3]; }
EXPORT const char *tt_name(int i) {
    return i == 0 ? "A" : i == 1 ? "ok" : "plain text";
}
