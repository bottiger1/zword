/* Loops of each shape a compiler lays out, compiled for the loops
   fixture (see README.md). */

#define NOINLINE __attribute__((noinline))

struct dog {
    int legs;
    int age;
    const char *name;
};

struct node {
    struct node *next;
    int value;
};

/* Counted loop over a signed bound: a guard, then a bottom-tested body. */
NOINLINE int sum(const int *a, int n) {
    int total = 0;
    for (int i = 0; i < n; i++)
        total += a[i] * 3;
    return total;
}

/* Pointer walk to an end pointer. */
NOINLINE int count_old(const struct dog *d, const struct dog *end) {
    int count = 0;
    for (; d != end; d++)
        if (d->age > 7)
            count++;
    return count;
}

/* Two exits: the end of the string and a match. */
NOINLINE const char *find(const char *s, char c) {
    for (; *s; s++)
        if (*s == c)
            return s;
    return 0;
}

/* Unsigned count, stores only. */
NOINLINE void fill(int *a, unsigned n, int v) {
    for (unsigned i = 0; i < n; i++)
        a[i] = v + (int)i;
}

/* Linked list walk: no induction variable. */
NOINLINE int list_sum(const struct node *p) {
    int total = 0;
    while (p) {
        total += p->value;
        p = p->next;
    }
    return total;
}

/* Nested loops with `continue` and a `break` out of the inner one. */
NOINLINE int nested(const int *grid, int rows, int cols) {
    int found = 0;
    for (int r = 0; r < rows; r++) {
        if (grid[r * cols] < 0)
            continue;
        for (int c = 0; c < cols; c++) {
            if (grid[r * cols + c] == 0)
                break;
            found += grid[r * cols + c];
        }
    }
    return found;
}

/* A loop whose counter is read after it ends. */
NOINLINE int first_zero(const int *a, int n) {
    int i;
    for (i = 0; i < n; i++)
        if (a[i] == 0)
            break;
    return i;
}

/* Bottom-tested by the source. */
NOINLINE unsigned digits(unsigned v) {
    unsigned n = 0;
    do {
        n++;
        v /= 10;
    } while (v);
    return n;
}

/* Step of two. */
NOINLINE long even_sum(const long *a, long n) {
    long total = 0;
    for (long i = 0; i < n; i += 2)
        total += a[i];
    return total;
}

__attribute__((visibility("default"))) int entry(void) { return 0; }
