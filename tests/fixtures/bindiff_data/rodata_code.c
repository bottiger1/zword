/* Read-only data linked into the executable segment beside .text, as
 * gold and GNU ld before -z separate-code (or with -z noseparate-code)
 * lay it out. EDIT_values changes a float constant and one entry of a
 * table of masks; nothing else changes. */
#define N __attribute__((noinline, visibility("default")))

N double t_float(double x) {
#ifdef EDIT_values
    return x * 1.5;
#else
    return x * 1.25;
#endif
}

static const int masks[8] = {1, 2, 4, 8, 16, 32, 64,
#ifdef EDIT_values
                             129
#else
                             128
#endif
};

N int t_table(int i) { return masks[i & 7]; }

N int t_same(int i) { return masks[i & 3] + 1; }
