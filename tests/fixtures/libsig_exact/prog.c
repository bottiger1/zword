/* A program linking lib.c statically; see README.md. */
#include <stddef.h>

int lsx_lookup(int i);
int lsx_outer(const char *s, int n);
void *lsx_alloc(size_t n);
void *lsx_alloc_array(size_t count, size_t size);
long lsx_twin_a(const long *p, long n);
long lsx_twin_b(const long *p, long n);
int lsx_zero(void);

#define N __attribute__((noinline))

/* The code of lsx_lookup with another table: not lsx_lookup. */
static const int other_table[8] = {8, 6, 7, 5, 3, 0, 9, 2};

N int user_lookup(int i) {
    return other_table[i & 7] * 3 + 1;
}

N long use_all(int argc, char **argv) {
    long values[4] = {argc, 2, 3, 4};
    char *p = lsx_alloc(16);
    char *q = lsx_alloc_array(4, 8);
    long r = lsx_outer(argv[0], argc) + lsx_lookup(argc) + user_lookup(argc);
    r += lsx_twin_a(values, 4) + lsx_twin_b(values, 3) + lsx_zero();
    return r + (p != q);
}

int main(int argc, char **argv) {
    return (int)use_all(argc, argv);
}
