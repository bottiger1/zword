/* A static library for exact and inexact library signature matches.
   Built by build.sh; see README.md. */
#include <stddef.h>
#include <stdlib.h>

#define N __attribute__((noinline))

/* A read-only table: lsx_lookup is checked by the table's bytes. */
const int lsx_table[8] = {3, 1, 4, 1, 5, 9, 2, 6};

N int lsx_lookup(int i) {
    return lsx_table[i & 7] * 3 + 1;
}

/* Calls only lsx_lookup and reads a string: exact when lsx_lookup is. */
N int lsx_outer(const char *s, int n) {
    static const char tag[] = "lsx-outer-tag";
    int sum = 0;
    for (int i = 0; i < n && s[i]; i++)
        sum += lsx_lookup(s[i]) ^ tag[i % 13];
    return sum;
}

/* Calls malloc and abort, which the library's set does not describe:
   in a stripped static program nothing confirms them (inexact). */
N void *lsx_alloc(size_t n) {
    void *p = malloc(n ? n : 1);
    if (!p)
        abort();
    return p;
}

/* A wrapper of lsx_alloc: exact only if lsx_alloc is. */
N void *lsx_alloc_array(size_t count, size_t size) {
    if (size && count > ((size_t)-1) / size)
        abort();
    return lsx_alloc(count * size);
}

/* Template twins: identical code under two names. */
N long lsx_twin_a(const long *p, long n) {
    long best = p[0];
    for (long i = 1; i < n; i++)
        if (p[i] > best)
            best = p[i];
    return best * 7 - n;
}

N long lsx_twin_b(const long *p, long n) {
    long best = p[0];
    for (long i = 1; i < n; i++)
        if (p[i] > best)
            best = p[i];
    return best * 7 - n;
}

/* Tiny: never named. */
N int lsx_zero(void) {
    return 0;
}
