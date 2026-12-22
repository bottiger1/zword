#include "shared.h"
DATA int g1, g2, g3;
DATA volatile int port;

/* One arm behind `a || (b && c)`. */
API int mixed(int a, int b, int c) {
    if (a > 1 || (b > 2 && c > 3)) { sink(1); sink(2); sink(a); return 5; }
    sink(9);
    return probe(b);
}
/* One arm behind four tests, one of them a call. */
API int called(int *p, int b, int c) {
    if (p == 0 || p[1] != b || probe(p[2]) || (b > c && p[3])) {
        sink(1); sink(2); sink(b); sink(5); sink(7);
        return -1;
    }
    sink(p[3]);
    sink(9);
    g1 = b;
    return 0;
}
/* A cleanup tail entered from four places with stores between them. */
API int cleanup(int *p, int b) {
    if (!p) goto bad;
    if (probe(b)) goto bad;
    g1 = p[0];
    if (probe(p[1])) goto bad;
    g2 = p[2];
    if (p[2] > 4) goto bad;
    return p[4];
bad:
    sink(1); sink(g3);
    g2 = 5;
    sink(b);
    g3 = 7;
    return -1;
}
/* A tail that two inner arms reach, past the code behind each. */
API int common(int *p, int b) {
    int r;
    if (p[0] > 3) {
        if (p[1] > 4) { g1 = 4; goto common; }
        r = probe(b);
    } else {
        if (p[2] == 9) { g2 = 8; goto common; }
        r = probe(p[4]);
    }
    sink(r);
    return r + b;
common:
    sink(5); sink(b);
    g3 = b;
    sink(p[3]); sink(6);
    return b;
}
/* The store runs between the tests: they are no one condition. */
API int stored_between(int a, int b) {
    if (a > 7) { sink(1); sink(2); sink(3); sink(4); return 1; }
    g1 = b;
    if (probe(b)) { sink(1); sink(2); sink(3); sink(4); return 1; }
    sink(8);
    return 0;
}
/* The second read runs only when the first is not 1. */
API int ports(int a) {
    if (port == 1 || port == 2) { sink(1); sink(2); sink(a); return 3; }
    sink(8);
    return 0;
}
/* The loop is left for two places. */
API int two_exits(int *a, int n) {
    int i;
    for (i = 0; i < n; i++) {
        if (probe(a[i])) return i;
        if (a[i] == 7) break;
    }
    sink(i);
    return -1;
}
/* A loop with two entries. */
API int two_entries(int a, int n) {
    if (a > 5) goto middle;
top:
    sink(1);
    n += probe(n);
middle:
    sink(2);
    n -= probe(a);
    if (n > 0) goto top;
    return n;
}
#if defined(_MSC_VER)
/* The tail is reached from inside the __try and from its handler. */
API int tried(int *p, int a) {
    int r;
    __try {
        if (a > 3) { r = 1; goto out; }
        sink(p[0]);
        if (probe(a)) { r = 4; goto out; }
        sink(p[1]);
        r = 5;
    } __except (1) {
        r = 2;
    }
out:
    sink(5); sink(a); sink(r); sink(6);
    return r;
}
#endif
