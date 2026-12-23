/* Atomic operations at the end of functions whose text prints that end once
   for each way into it. What is computed from the old value follows the
   operation each time. */
#include <stdint.h>
#define API __attribute__((noipa, visibility("default")))

static uint32_t one, two, three, four;

/* `a ? &one : &three` is known where `a & 7` is zero, so the end behind it
   has several ways in. */
#define PICK                                                                   \
    uint32_t *p;                                                               \
    switch (a & 7) {                                                           \
    case 0: m[0] += b; p = &one; break;                                        \
    case 1: p = &two; break;                                                   \
    case 2: p = &three + 9; break;                                             \
    case 5: p = &three; break;                                                 \
    default: p = &four; break;                                                 \
    }                                                                          \
    for (int j = 0; j < (int)(a & 7); j++) m[j] += j * b;                      \
    b += (a ? &one : &three)[b & 3];                                           \
    *(uint16_t *)p = (uint16_t)b;

/* The test of the old value and the choice behind it. */
API uint64_t swapped(uint64_t a, uint64_t b, uint64_t *m) {
    PICK
    uint32_t old = __sync_val_compare_and_swap(p, (uint32_t)b, (uint32_t)a);
    return old == (uint32_t)b ? b : old;
}
API uint64_t swapped_value(uint64_t a, uint64_t b, uint64_t *m) {
    PICK
    return b ^ __sync_val_compare_and_swap(p, (uint32_t)b, (uint32_t)a);
}
/* The new value is computed from the old one. */
API uint64_t added(uint64_t a, uint64_t b, uint64_t *m) {
    PICK
    uint32_t sum = __sync_add_and_fetch(p, (uint32_t)a);
    return b ^ (sum == 0 ? 77 : sum * 5);
}
/* Nothing is computed between the old value and the store. */
API uint64_t exchanged(uint64_t a, uint64_t b, uint64_t *m) {
    PICK
    return b ^ __atomic_exchange_n(p, (uint32_t)a, __ATOMIC_SEQ_CST);
}
