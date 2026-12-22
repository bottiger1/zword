#include "order.h"
DATA int g1, g2, g3;

/* The arm of a loop that compilers move behind the function: it goes on with
   the loop, and stands in it. */
API int rare_arm(int *p, int n) {
    int i, sum = 0;
    for (i = 0; i < n; i++) {
        int v = probe(p[i]);
        if (UNLIKELY(v < 0)) {
            sink(1); sink(i); sink(p[0]);
            v = probe(i);
        }
        sum += v;
        sink(v);
    }
    sink(2);
    return sum;
}
/* A tail that jumps before and behind the loop reach. */
API int shared_end(int *p, int n) {
    int i;
    if (probe(p[0])) goto bad;
    for (i = 1; i < n; i++) {
        if (probe(p[i]) == 7) goto bad;
        sink(p[i]);
    }
    if (probe(n)) goto bad;
    g1 = n;
    return 0;
bad:
    sink(11); sink(12); sink(g2); sink(g3);
    g2 = 5; g3 = 6;
    return -1;
}
/* The code of the one item the loop looks for, nested in the loop. */
API int picked(struct item *it, int key) {
    for (;;) {
        sink(50);
        if (probe(it->key) == key) {
            sink(51);
            if (it->a > 3) {
                sink(52);
                if (probe(it->n)) {
                    sink(53);
                    if (it->n > 5) { sink(54); sink(55); }
                    sink(56);
                }
                sink(57);
            }
            sink(58); sink(59);
            break;
        }
        sink(60);
        it = it->next;
    }
    sink(61);
    return key;
}
/* Each test that fails goes on with the next pass. */
API void passes(int n) {
    while (probe(n)) {
        sink(70);
        if (!probe(71)) continue;
        sink(72);
        if (probe(73)) {
            sink(74);
            if (probe(75)) { sink(76); if (probe(77)) { sink(78); sink(79); } }
        }
        sink(80);
    }
}
