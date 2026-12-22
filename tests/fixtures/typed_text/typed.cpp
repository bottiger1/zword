// The functions the test `typed_text_is_the_source_again` reads.
#include "typed.h"
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline, noipa))
#endif

extern "C" { volatile int sink = 0; static struct Item *current; }

// Two names for one value.
API void set_mode(struct Item *item) { item->mode = MODE_GO; }
API int is_end(struct Item *item) { return item->mode == MODE_END; }
// A sum of flags the names cover, and one with a bit (4) none does.
API void set_caps(struct Item *item) { item->caps = (enum Caps)(CAP_SWIM | CAP_DIG); }
API void set_odd_caps(struct Item *item) { item->caps = (enum Caps)(CAP_SWIM | 4); }
// An enum in a field that is an integer, and wider.
API void set_wide(struct Item *item) { item->wide_mode = MODE_END; }
// Two members of one union.
API void slot_float(struct Item *item, float value) { item->slot.f = value; }
API int slot_byte(struct Item *item) { return item->slot.b[1]; }
// A bit-field.
API int kind_of(struct Item *item) { return item->kind; }
// Members read and written at another width or type.
API unsigned weight_bits(struct Item *item) { return *(unsigned *)&item->weight; }
API void mode_byte(struct Item *item) { *(unsigned char *)&item->mode = 3; }
API void clear_pair(struct Item *item) { *(unsigned long long *)&item->mode = 0; }
// Floats and pointers.
API void move_to(struct Item *item, const struct Item *from) { item->at.y = from->weight; }
API float table_weight(struct Item *item, int n) { return item->table[n]->next->weight; }
API void link(struct Item **place, struct Item *item) { (*place)->next = item; }
// A callee with a prototype.
API NOINLINE void place(struct Item *item, enum Mode mode, float weight) {
    item->mode = mode;
    item->weight = weight;
    sink = mode;
}
API void place_end(struct Item *item) { place(item->next, MODE_END, item->weight); sink = 1; }
// The address of a member; a pointer that is a global.
API NOINLINE void reset(struct Point *point) { point->x = 0; sink = 2; }
API void reset_at(struct Item *item) { reset(&item->at); sink = 3; }
API void select_item(struct Item *item) { current = item; }
API void select_caps(void) { current->caps = CAP_FLY; }
// A result in memory of the caller's.
API struct Item copy_of(const struct Item *from) { struct Item to = *from; return to; }
// The test states another prototype for this one: a float, returned.
API int count_up(int *count) { return *count += 2; }
