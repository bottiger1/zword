// The types of values loaded from members and globals, members of unions and
// elements of global arrays. See README.md.
#include <stdint.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;
#define HIDDEN
#else
#define NOINLINE __attribute__((noipa))
#define HIDDEN __attribute__((visibility("hidden")))
#endif
#define API extern "C" NOINLINE

struct Step { float x, y; int room; int flags; Step *next; Step *back; };
struct Route { int64_t id; Step *first; int size; };
struct Chain { Step *first; int64_t id; };
struct Value {
    union { int number; float real; const char *text; };
    int kind;
};
struct Shelf { int64_t id; char *label; const int *counts; unsigned char *bytes; void *any; Value value; };
struct Animal { int legs; int age; };
struct Shape { virtual int area(int k); virtual int side(int k); int sides; };
struct Bird : Animal { int wings; int color; };

// An element of `rates` is read as one of `sizes` with a bias, and `marks`
// begins where `rates` ends.
struct Rate { int code; int step; float factor; int spare; };
struct Other { int64_t a; double b; int64_t c; };
HIDDEN extern Rate g_rates[6];
HIDDEN extern Other g_others[5];
HIDDEN extern int g_low[4], g_high[4];
HIDDEN Rate g_rates[6] = {{1, 2, 3.0f, 4}, {5, 6, 7.0f, 8}};
HIDDEN Other g_others[5] = {{1, 2.0, 3}};
HIDDEN int g_low[4] = {1, 2, 3, 4};
HIDDEN int g_high[4] = {5, 6, 7, 8};
HIDDEN Step *g_step;
HIDDEN Step g_spare_step = {1.0f, 2.0f, 3, 4, 0, 0};

API int use(int64_t a) { return (int)(a * 3); }
API void take_any(void *p) { *(volatile int64_t *)p = 1; }

// A pointer to a known structure, from a member.
API void detach(Route *r) {
    Step *s = r->first;
    if (!s) return;
    if (s->back) s->back->next = s->next;
    if (s->next) s->next->back = s->back;
    r->first = s->next;
    r->size--;
}
// The same where the member is the first: `(T *)*p`.
API void detach_first(Chain *c) {
    Step *s = c->first;
    int room = s->room;
    if (s->next) s->next->back = s->back;
    if (s->back) s->back->next = s->next;
    s->flags = use(room);
}
// The address of a global in a pointer to its type.
API void push(void) {
    g_spare_step.next = g_step;
    g_step = &g_spare_step;
}
API void push_behind(Step *s) { s->next = &g_spare_step; }
// Pointers to numbers.
API int label_length(Shelf *s) {
    char *p = s->label;
    if (!p) return 0;
    int n = use(s->id);
    return p[n] + p[1];
}
API int count_sum(Shelf *s, int n) {
    const int *p = s->counts;
    int sum = 0;
    for (int i = 0; i < n; i++) sum += p[i];
    return sum + use(sum);
}
// The source reads other numbers through it than it is declared to have.
API int64_t bytes_as_longs(Shelf *s, int n) {
    int64_t *p = (int64_t *)s->bytes;
    int64_t sum = use(s->id);
    for (int i = 0; i < n; i++) sum += p[i];
    return sum;
}
// One variable, two types: bytes on one way, `int`s on the other.
API int two_kinds(Shelf *s, int which) {
    const void *p;
    if (which) p = s->bytes; else p = s->counts;
    int n = use(s->id);
    return *(const unsigned char *)p + n;
}
// The union: a number, a `float` and a pointer at one place.
API float value_real(Value *v) { return v->kind == 1 ? v->real : 0.0f; }
API int value_number(Value *v) { return v->kind == 2 ? v->number + 1 : 0; }
API void set_real(Value *v, float x) { v->kind = 1; v->real = x * 2.0f; }
API void set_number(Value *v, int x) { v->kind = 2; v->number = x * 5; }
API int number_as_real(Value *v) { return (int)(float)v->number; }
API void move_value(Value *a, const Value *b) { a->number = b->number; }
// A base class on one way, the derived one on the other.
API int bird_or_animal(Animal *a, int bird) {
    if (bird) { Bird *b = static_cast<Bird *>(a); return b->wings + b->color; }
    return a->legs + a->age;
}
// Elements of global arrays.
API float rate_factor(int i) { return g_rates[i].factor; }
API int rate_step(int i) { return g_rates[i - 1].step; }
API double other_b(int i) { return g_others[i].b; }
API void set_other(int64_t i, int64_t v) { g_others[i].c = v; }
// Either of two arrays of `int`s: `g_low[i]` is `g_high[i - 4]`.
API int low(int i) { return g_low[i]; }
API int high(int i) { return g_high[i - 4]; }
// A number that lies in an array and is none of its members.
API float rate_step_as_float(int i) { return *(float *)((char *)g_rates + 4 + i * 16); }
// The table of functions is no `void **` of data.
API int shape_sum(Shape *s) { int n = s->side(3); return n + s->area(n); }
// A pointer to a member the source reads and writes through is that member.
struct Bits { int64_t id; unsigned int words[8]; bool &changed; };
API void raise_flags(Route *r) {
    int *p = &r->first->flags;
    use(r->id);
    if (*p & 4) return;
    *p |= 8;
}
API void set_bit(Bits *b, int i) {
    unsigned int *p = &b->words[i >> 5];
    use(b->id);
    *p |= 1u << (i & 31);
}
API void mark(Bits *b, bool v) { b->changed |= v; }
