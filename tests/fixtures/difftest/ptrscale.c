/* Fixture: texts read with the unit's own types (DWARF from the ELF image,
 * the PDB beside the PE image). A typed pointer the text computes with in
 * bytes, members of another signedness than the access, and members that
 * are arrays or structures read as one integer must keep the value the
 * machine code computes. */
#include "t1corpus.h"

/* t1-types */
struct item { uint16_t w; uint16_t h; int32_t flags; };
struct pair { int32_t a, b; };
struct holder {
    struct item pool[4];
    struct item *volatile items;
    int32_t *volatile nums;
    int32_t flags;
    signed char sc;
    char name[8];
    struct pair pr;
};
/* t1-types-end */

/* A pointer member indexed by a variable: C steps by the element. */
T1_NOINLINE T1 int64_t ps_field(struct holder *self, int64_t i) {
    self->items = self->pool;
    return self->items[i & 3].h;
}
T1_NOINLINE T1 int64_t ps_ints(struct holder *self, int64_t i) {
    self->nums = (int32_t *)self->pool;
    return self->nums[(i & 7) + 1];
}
/* A pointer member moved by bytes. */
T1_NOINLINE T1 int64_t ps_step(struct holder *self, int64_t k) {
    self->items = self->pool;
    self->items = (struct item *)((char *)self->items + (k & 15));
    return (int64_t)((char *)self->items - (char *)self->pool);
}
/* A signed member read as unsigned: compared, widened, shifted. */
T1_NOINLINE T1 uint64_t ps_cmp(struct holder *self) { return (uint32_t)self->flags > 5u; }
T1_NOINLINE T1 uint64_t ps_zext(struct holder *self) { return (uint32_t)self->flags; }
T1_NOINLINE T1 uint64_t ps_shift(struct holder *self) { return (uint32_t)self->flags >> 3; }
T1_NOINLINE T1 int64_t ps_char(struct holder *self) { return (uint8_t)self->sc + 1; }
/* An array and a structure member read as one 8-byte integer. */
T1_NOINLINE T1 uint64_t ps_name(struct holder *self) {
    uint64_t x;
    __builtin_memcpy(&x, self->name, 8);
    return x;
}
T1_NOINLINE T1 uint64_t ps_pair(struct holder *self) {
    uint64_t x;
    __builtin_memcpy(&x, &self->pr, 8);
    return x * 3;
}
/* A typed parameter indexed by a variable. */
T1_NOINLINE T1 int64_t ps_param(struct item *p, int64_t i) { return p[i & 3].h; }
