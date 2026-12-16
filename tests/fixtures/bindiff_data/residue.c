/* Three builds of one file for a residue filter: S (the shared build),
 * X and Y (two builds diffed against S). f_same is the same in X and Y
 * and other in S (a difference both diffs share); f_diff is other in all
 * three (a change on top of that difference); f_only differs in X alone.
 * f_ptrs reads a read-only table of pointers to functions that are the
 * same in X and Y, and is like f_same. */

__attribute__((visibility("hidden"))) int g_scale = 3;

__attribute__((noinline)) int f_same(int a) {
#ifdef BUILD_S
    return a * g_scale + 11;
#else
    return a * g_scale - 7;
#endif
}

__attribute__((noinline)) int f_diff(int a) {
#if defined(BUILD_S)
    return (a ^ 0x55) + g_scale;
#elif defined(BUILD_X)
    return (a ^ 0x66) + g_scale;
#else
    return (a ^ 0x77) + g_scale;
#endif
}

__attribute__((noinline)) int f_only(int a) {
#ifdef BUILD_X
    return a - g_scale * 5;
#else
    return a - g_scale * 9;
#endif
}

__attribute__((noinline)) int f_keep(int a) { return a * a - g_scale; }

static int (*const table[])(int) = {f_same, f_keep};

__attribute__((noinline)) int f_ptrs(int a) {
#ifdef BUILD_S
    return table[a & 1](a) + 1;
#else
    return table[a & 1](a) + 2;
#endif
}

int entry(int a) { return f_same(a) + f_diff(a) + f_only(a) + f_ptrs(a) + f_keep(a); }
