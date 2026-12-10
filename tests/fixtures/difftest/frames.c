/* Fixture: frame arrays reached through a pointer walked below where it
 * starts (tools/difftest/corpus/pointers.c). Each may write a[0], which
 * the function then returns. */
#include "t1corpus.h"

T1 int32_t fr_walk_down(uint32_t n) {
    int32_t a[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    int32_t *p = &a[7];
    uint32_t m = n % 9;
    while (m--) *p-- = 0;
    return a[0];
}
T1 int32_t fr_walk_from(uint32_t n, uint32_t k) {
    int32_t a[8];
    a[0] = 7;
    a[7] = 1;
    int32_t *p = &a[4 + (k & 3)];
    uint32_t m = n % (6 + (k & 3));
    while (m--) {
        *p = 0;
        p--;
    }
    return a[0];
}
T1 int32_t fr_lowered(uint32_t k) {
    int32_t a[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    int32_t *p = &a[7];
    p -= (k & 7);
    *p = 0;
    return a[0];
}
