#include "order.h"
/* Conditions that need a statement or a choice between their tests. */
struct part { int kind, size, left, flags; };

/* The load of `size` stands between the two tests, and is used behind them. */
API void either_loads(struct part *p) {
    int v;
    if (p->kind == 1 || (v = p->size) == 7) {
        sink(10); sink(11); sink(12);
        return;
    }
    sink(v); sink(13); sink(v);
}
/* The same with `&&`, and a third test behind the load. */
API int both_load(struct part *p) {
    int v;
    if (p->kind > 4 && (v = p->left) > 9 && p->flags != 3) {
        sink(v); sink(20);
        return v;
    }
    sink(21); sink(22); sink(23);
    return 5;
}
/* The test reads what was loaded twice. */
API void read_twice(struct part *p) {
    int v;
    if (p->kind == 1 || (v = p->size, v * v == 49)) {
        sink(30); sink(31); sink(32);
        return;
    }
    sink(v); sink(33); sink(v);
}
/* A store between the tests is no operand of one. */
API void stores_between(struct part *p) {
    if (p->kind == 1) goto same;
    p->left = 6;
    if (p->size == 7) goto same;
    sink(43); sink(44);
    return;
same:
    sink(40); sink(41); sink(42);
}
/* One test of two, which `kind` chooses. */
API void chosen(struct part *p) {
    if (p->kind ? p->size == 7 : p->left > 3) {
        sink(50); sink(51); sink(52);
    } else {
        sink(53); sink(54); sink(55);
    }
    sink(56);
}
/* Compiled as a jump over `size - 3`; the labels are those of the source. */
API int numbered(struct part *p) {
    switch (p->size) {
    case 3: sink(60); sink(61); break;
    case 4: sink(62); probe(1); break;
    case 5: sink(63); probe(2); break;
    case 6: sink(64); probe(3); break;
    case 7: sink(65); probe(4); break;
    case 8: sink(66); probe(5); break;
    default: sink(67); break;
    }
    sink(68);
    return 5;
}
