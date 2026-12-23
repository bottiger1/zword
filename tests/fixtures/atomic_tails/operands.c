/* Atomic operations whose operands are computed from memory: what the
   machine code reads before the operation is not read again behind it. */
#include <stdint.h>

int swap_own(uint32_t *p, uint32_t a, uint32_t b) {
    return __sync_bool_compare_and_swap(p, *p ^ a, b);
}

uint32_t add_own(uint32_t *p, uint32_t a) {
    return __sync_add_and_fetch(p, *p ^ a);
}

int swap_volatile(volatile uint32_t *p, uint32_t a, uint32_t b) {
    uint32_t x = *p;
    return __sync_bool_compare_and_swap(p, x ^ a, b);
}

/* The other pointer may name the same memory. */
int swap_other(uint32_t *p, uint32_t *q, uint32_t b) {
    return __sync_bool_compare_and_swap(p, *q + 5, b);
}

/* The load is in a block of its own. */
int swap_far(uint32_t *p, uint32_t *q, uint32_t b) {
    uint32_t x = *q;
    if (b & 1)
        return 7;
    return __sync_bool_compare_and_swap(p, x + 5, b);
}
