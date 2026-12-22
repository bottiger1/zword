/* Tables code indexes, compared between a build with its symbol table and a
 * stripped one. bt_tab ends where the symbol table says bt_next starts, and
 * no code names bt_next (bt_rows holds its address); the gap after each table
 * is alignment. EDIT changes the sixth entry of bt_tab and of bt_seed. */
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
#ifdef EDIT
#define SIXTH 99
#else
#define SIXTH 9
#endif
#define TABLE __attribute__((aligned(32))) unsigned char
static const TABLE bt_other[24] = {
    31, 41, 59, 26, 53, 58, 97, 93, 23, 84, 62, 64,
    33, 83, 27, 95, 28, 84, 19, 71, 69, 39, 93, 75,
};
static const TABLE bt_tab[24] = {
    3, 1, 4, 1, 5, SIXTH, 2, 6, 5, 3, 5, 8,
    9, 7, 9, 3, 2, 3, 8, 4, 6, 2, 6, 4,
};
static const TABLE bt_next[24] = {
    2, 7, 1, 8, 2, 8, 1, 8, 2, 8, 4, 5,
    9, 0, 4, 5, 2, 3, 5, 3, 6, 0, 2, 8,
};
static const unsigned char *const bt_rows[2] = {bt_tab, bt_next};
static TABLE bt_seed[24] = {
    1, 6, 1, 8, 0, SIXTH, 3, 9, 8, 8, 7, 4,
    9, 8, 9, 4, 8, 4, 8, 2, 0, 4, 5, 8,
};
EXPORT int bt_same(unsigned i) { return bt_other[i % 24] - 3; }
EXPORT int bt_index(unsigned i) { return bt_tab[i % 24] + 1; }
EXPORT int bt_row(unsigned r, unsigned i) { return bt_rows[r & 1][i % 24] * 7; }
EXPORT int bt_count(unsigned i) { return ++bt_seed[i % 24]; }
