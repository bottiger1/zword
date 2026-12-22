// References, whose names are the objects, and pointers a sum is tested or
// compared as a number of. See README.md.
#include <stdint.h>
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
#else
#define API extern "C" __attribute__((noipa))
#endif

struct Item { int kind; float size; Item *next; int64_t parts[4]; };
struct Span { char *end, *cur; signed char x; };

API int same(const int64_t &a, const int64_t &b) { return &a == &b; }
API uint32_t low(const int64_t &r, uint32_t n) { return *(const uint8_t *)&r + n; }
API int64_t get(const int64_t &r, uint32_t n) { return n + r; }
API uint64_t address(int64_t &r) { return (uint64_t)&r; }
API int64_t *pointer(int64_t &r) { return &r; }
API int64_t &itself(int64_t &r) { return r; }
API const int64_t *larger(const int64_t &a, const int64_t &b) { return a < b ? &b : &a; }
API const int64_t &larger_ref(const int64_t &a, const int64_t &b) { return a < b ? b : a; }
API int64_t &part(Item &item) { return item.parts[2]; }
API void put(int64_t &r, int64_t v) { r = v; }
API void put_moved(int64_t &&r, int64_t v) { r = v; }
API void link(Item &item, Item **place) { *place = &item; }
API void member(Item &item, const Item &from) { item.kind = from.kind; item.next = from.next; }
API int64_t after(const int64_t &r, int64_t i) { return (&r)[i]; }
API void both(int64_t &r, int64_t v) { put(r, v); put(r, v + 1); }
API int64_t given(int64_t &r) { return *pointer(r) + r; }
API int walk(Item &first, int kind) {
    int n = 0;
    for (Item *at = &first; at; at = at->next) n += at->kind == kind;
    return n;
}

API int sum_set(char *p, int64_t n) { return (uint64_t)p + n != 0; }
API int sum_three(char *end, uint64_t x) { return (uint64_t)end + 3 + x != 0; }
API int between(char *end, char *cur, uint32_t x) { return (uint64_t)end + 3 - (uint64_t)cur + x != 0; }
API int span_left(Span *s, Span *n) { s->end += 3; return s->end - n->cur + s->x != 0; }
API int below(char *p, uint64_t n) { return (uint64_t)p + n < 0x1000; }
API uint64_t low_bits(char *p, uint64_t n) { return ((uint64_t)p + n) & 7; }
API int64_t eighth(char *p, uint64_t n) { return (int64_t)((uint64_t)p + n) >> 3; }
API int is_set(char *p) { return p != 0; }
API char *further(char *p, int64_t n) { return p + n; }
