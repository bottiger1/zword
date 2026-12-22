#include "given.h"

API int64_t total(const Item &item, int64_t n) { return item.kind + item.parts[3] * n; }
API void bump(int64_t &value, int64_t by) { value += by; }
API void settle(Item *item) { item->kind = 0; }
API Item &chosen(Item &a, Item &b, int which) { return which ? b : a; }

API int64_t of_pointer(Item *p) { return total(*p, 3) + 1; }
API int64_t of_member(Pair *p) { return total(p->second, 1) + 1; }
API int64_t of_next(Item *p) { return total(*p->next, 2) + 1; }
API void of_part(Item *p, int64_t by) { bump(p->parts[1], by); p->kind = 1; }
API int64_t of_local(int64_t n) { int64_t v = n; bump(v, 4); return v; }
API int64_t of_number(uint64_t n) { return total(*(Item *)(n + 8), 1) + 1; }
API void still(Item *p) { settle(p); p->kind = 2; }
API int kind_of(Item *a, Item *b, int which) { return chosen(*a, *b, which).kind; }
API int64_t address_of(Item *a, Item *b, int which) { return (int64_t)&chosen(*a, *b, which) + 8; }
API Item &again(Item &a, int which) { return chosen(a, *a.next, which); }
