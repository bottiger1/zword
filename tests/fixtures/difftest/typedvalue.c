/* Fixture: texts read with the unit's own types, where C gives a member's
 * value another meaning than the machine code gives its bits. A signed
 * member inside an address is widened with its sign; two byte pointers
 * subtract to a signed `ptrdiff_t`; a store to a `_Bool` keeps only
 * whether the value is zero. */
/* t1-gcc */
#include "t1corpus.h"

/* t1-types */
struct scan {
    char *cur, *end;
    signed char sc;
    _Bool flag, more;
    int16_t sh;
    int32_t idx;
    uint8_t out, raw;
    uint32_t word;
};
/* t1-types-end */

uint8_t tv_tab[256] = { [0] = 3, [1] = 5, [7] = 9, [9] = 77, [127] = 11, [128] = 13, [240] = 21, [255] = 17 };
uint8_t tv_wide[1024] = { [0] = 1, [511] = 2, [1023] = 4 };

/* Signed members as an index: one byte of the loaded value is kept, all
 * 64 bits of the index count. */
T1_NOINLINE T1 int64_t tv_class(struct scan *s) { s->out = tv_tab[(uint8_t)s->sc]; return 0; }
T1_NOINLINE T1 int64_t tv_class_xor(struct scan *s) { s->out = tv_tab[(uint8_t)(s->sc ^ 0x55)]; return 0; }
T1_NOINLINE T1 int64_t tv_class_ptr(struct scan *s, uint8_t *tab) { s->out = tab[(uint8_t)s->sc]; return 0; }
T1_NOINLINE T1 int64_t tv_class_short(struct scan *s) { s->out = tv_wide[(uint16_t)s->sh >> 6]; return 0; }
T1_NOINLINE T1 int64_t tv_class_param(struct scan *s, int8_t c) { s->out = tv_tab[(uint8_t)c]; return 0; }
/* Only the low byte goes on: no index, the sign does not matter. */
T1_NOINLINE T1 int64_t tv_low(struct scan *s) { s->out = (uint8_t)(s->sc + 3); return 0; }

/* Byte pointers subtracted: the machine code compares, divides and shifts
 * the difference as unsigned, or as signed. */
T1_NOINLINE T1 int64_t tv_room(struct scan *s) { return (uint64_t)s->end - (uint64_t)s->cur > 15 ? 7 : 9; }
T1_NOINLINE T1 int64_t tv_room_signed(struct scan *s) { return (int64_t)((uint64_t)s->end - (uint64_t)s->cur) > 15 ? 7 : 9; }
T1_NOINLINE T1 uint64_t tv_shift(struct scan *s) { return ((uint64_t)s->end - (uint64_t)s->cur) >> 4; }
T1_NOINLINE T1 uint64_t tv_div(struct scan *s) { return ((uint64_t)s->end - (uint64_t)s->cur) / 24; }
T1_NOINLINE T1 int64_t tv_room_past(struct scan *s) { return (uint64_t)s->end - (uint64_t)s->cur - 2 >= 8 ? 1 : 2; }
T1_NOINLINE T1 int64_t tv_order(struct scan *s) { return (uint64_t)s->cur < (uint64_t)s->end ? 5 : 6; }
T1_NOINLINE T1 int64_t tv_room_param(char *a, char *b) { return (uint64_t)a - (uint64_t)b > 100 ? 3 : 4; }

/* Any byte written over a `_Bool`, then the bytes of the structure. */
T1_NOINLINE T1 int64_t tv_byte(struct scan *s, uint8_t v) { __builtin_memcpy(&s->flag, &v, 1); return 0; }
T1_NOINLINE T1 int64_t tv_copy(struct scan *s) { __builtin_memcpy(&s->flag, &s->raw, 1); return 0; }
T1_NOINLINE T1 int64_t tv_byte_back(struct scan *s, uint8_t v) {
    uint8_t b;
    __builtin_memcpy(&s->more, &v, 1);
    s->word = v * 3u;
    __builtin_memcpy(&b, &s->more, 1);
    return b;
}
/* A truth value stored as one. */
T1_NOINLINE T1 int64_t tv_truth(struct scan *s) { s->flag = s->idx > 5; s->more = 1; return 0; }
T1_NOINLINE T1 int64_t tv_bit(struct scan *s) { s->flag = s->word & 1; return 0; }
