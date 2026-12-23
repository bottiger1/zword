// What a function returns by reference, and what is read through it. See
// README.md.
#include <stdint.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#else
#define NOINLINE __attribute__((noipa))
#endif
#define API extern "C" NOINLINE

struct Item { int64_t a; int32_t b; int16_t c[6]; Item *next; };
struct Box { int64_t kind; Item items[4]; Item &at(int i); };

API Item &pick(Item &item, int i) { return (&item)[i & 1]; }
API int64_t &slot(int64_t &first, int i) { return (&first)[i & 3]; }
API uint8_t &octet(Item &item, int i) { return ((uint8_t *)&item)[i & 7]; }
API void settle(Item *item) { item->a = 0; }
NOINLINE Item &Box::at(int i) { return items[i & 3]; }

API int member(Item *p, int i) { return pick(*p, i).b; }
API int chain(Item *p) { return pick(*p, 1).next->b; }
API int32_t *address(Item *p) { return &pick(*p, 1).b; }
API void store(Item *p, int v) { pick(*p, 1).b = v; }
API int64_t element(int64_t *q, int k) { return (&slot(*q, k))[1]; }
API int32_t half(int64_t *q, int k) { return ((int32_t *)&slot(*q, k))[1]; }
API int scaled(Item *p, int i) { return pick(*p, i).c[i & 3]; }
API int byte(Item *p) { return (&octet(*p, 1))[3]; }
API int64_t distance(int64_t *q) { return (uint64_t)&slot(*q, 1) - (uint64_t)q; }
API int method(Box *box, int i) { return box->at(i).b; }
API int64_t first(Item *p) { return pick(*p, 1).a + 1; }
API void passed(Item *p) { settle(&pick(*p, 1)); p->b = 1; }
API bool same(Item *p, int i) { return &pick(*p, i) == p; }
API Item *plain(Item *p) { return &pick(*p, 1); }
