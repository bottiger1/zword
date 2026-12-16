/* Tables the image defines and exports, read only through pointers the
 * loader binds by name: f_ind through a read-only table of pointers, f_sp
 * through a writable pointer reached by its GOT slot. The builds differ
 * in one word of g_tab and one field of g_s (VER 1 and 2). */
#define KEEP __attribute__((noinline, visibility("default")))
const int g_tab[4] = {10, 20, 30, VER == 1 ? 40 : 41};
const int g_two[4] = {1, 2, 3, 4};
static const int *const ptab[2] = {g_tab, g_two};
KEEP int f_ind(int i, int j) { return ptab[i & 1][j & 3]; }

struct pair {
    int a, b;
    const char *s;
};
const struct pair g_s = {1, VER == 1 ? 2 : 3, "x"};
const struct pair *sp[1] = {&g_s};
KEEP int f_sp(void) { return sp[0]->b; }
KEEP int f_keep(int x) { return x * 3 + 1; }
