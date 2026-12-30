// Calls of functions that take fewer arguments than registers, whose code
// calls something else before it writes the registers past its parameters.
// Build with ./build.sh msvc. The linker merges identical functions.
#include <stdarg.h>
#include <stddef.h>
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)

extern "C" int _fltused = 0;
extern "C" __declspec(dllexport) void (*sink)(const char *, va_list) = 0;
extern "C" __declspec(dllexport) int (*hook)(int, int, int, int) = 0;
extern "C" __declspec(dllexport) int (*next_one)(int) = 0;
extern "C" __declspec(dllexport) void *(*heap)(size_t) = 0;
extern "C" __declspec(dllexport) int level = 0;

struct Pair { int a, b; };
struct Big { int a[6]; };

NOINLINE void say(const char *format, ...) {
    va_list list;
    va_start(list, format);
    sink(format, list);
}
// `say` keeps R8 and R9 as they came: nothing says which it was given.
NOINLINE void tell() { if (level < 0) say("low\n"); }

struct Thing {
    int n;
    Thing *next;
    NOINLINE int none() { tell(); return hook(n, 5, 1, 2) + 1; }
    NOINLINE int one(int k) { tell(); return hook(k, n, 1, 2) + 1; }
    NOINLINE int two(int a, int b) { tell(); return hook(n, a, b, 2) + 1; }
    NOINLINE int number(int *p, float x) { tell(); level = (int)x; return hook(*p, n, 1, 2) + 1; }
    NOINLINE int pair(Pair p) { tell(); return hook(p.a, p.b, 1, 2) + 1; }
    // Its result goes through a pointer after `this`.
    NOINLINE Big big(int k) { tell(); Big b = {{hook(k, n, 1, 2), 1, 2, 3, 4, 5}}; return b; }
    NOINLINE int again(int k) { if (next) return next->again(k) * 2; tell(); return n * k; }
    // Hands R8 and R9 to `say` itself.
    NOINLINE int says(int k) { say("says\n"); return n * k; }
};
NOINLINE void *make(size_t n) { tell(); return heap(n); }
// Leaves by a jump through a pointer, R8 and R9 as they came.
NOINLINE int leave(int n) { if (n < 0) { tell(); return 1; } return next_one(n); }
// One function after the link, of two prototypes.
NOINLINE int merged(int n) { tell(); return hook(n, 1, 1, 1) * 17; }
NOINLINE int merged_too(int n, int) { tell(); return hook(n, 1, 1, 1) * 17; }
// And of one.
NOINLINE int same(int n) { tell(); return hook(n, 1, 1, 1) * 19; }
NOINLINE int same_too(int n) { tell(); return hook(n, 1, 1, 1) * 19; }

// All four registers are given to a function not known, which leaves anything
// in them for the next call.
#define BEFORE hook(3, 4, 5, 6);
EXPORT int call_none(Thing *t, int a, int b) { BEFORE return t->none() + 1; }
EXPORT int call_one(Thing *t, int a, int b) { BEFORE return t->one(a) + 1; }
EXPORT int call_two(Thing *t, int a, int b) { BEFORE return t->two(a, b) + 1; }
EXPORT int call_number(Thing *t, int a, int b, float f) { BEFORE return t->number(&a, f) + 1; }
EXPORT int call_pair(Thing *t, int a, int b) { BEFORE Pair p = {a, b}; return t->pair(p) + 1; }
EXPORT int call_big(Thing *t, int a, int b) { BEFORE Big r = t->big(a); return r.a[0] + r.a[1]; }
EXPORT int call_again(Thing *t, int a, int b) { BEFORE return t->again(a) + 1; }
EXPORT int call_make(Thing *t, int a, int b) { BEFORE return make(24) != 0; }
EXPORT int call_says(Thing *t, int a, int b) { BEFORE return t->says(a) + 1; }
EXPORT int call_leave(Thing *t, int a, int b) { BEFORE return leave(a) + 1; }
EXPORT int call_merged(Thing *t, int a, int b) { BEFORE return merged(a) + 1; }
EXPORT int call_merged_too(Thing *t, int a, int b) { BEFORE return merged_too(a, b) + 2; }
EXPORT int call_same(Thing *t, int a, int b) { BEFORE return same(a) + 1; }
EXPORT int told(Thing *t, int a, int b) { BEFORE say("got %d\n", a); return ++level; }
EXPORT int told_two(Thing *t, int a, int b) { BEFORE say("%s: %d\n", "x", b); return ++level; }
EXPORT int told_none(Thing *t, int a, int b) { BEFORE say("done\n"); return ++level; }
// A value given beyond the conversions, and a format nobody knows here.
EXPORT int told_more(Thing *t, int a, int b) { BEFORE say("only %d\n", a, b); return ++level; }
extern "C" __declspec(dllexport) const char *format = 0;
EXPORT int told_any(Thing *t, int a, int b) { BEFORE say(format, a); return ++level; }

// Values the caller computed for itself are still in RDX, R8 or R9 at a call
// that takes none of them.
struct Row { int size, used, limit, step; Thing *owner; };
EXPORT int left_values(Row *row, int a, int b) {
    int more = row->used + a;
    if (more > row->limit) more = row->limit;
    row->used = more;
    return row->owner->none() + 1;
}
EXPORT int left_result(Row *row, int a, int b) {
    int more = hook(a, b, 1, 2) * 3;
    row->used = more;
    row->step = more + a;
    return same(b) + more;
}
EXPORT void left_loop(Row *row, int count, int by) {
    for (int i = 0; i < count; i++) {
        int next = row[i].used * by;
        if (next > row[i].limit) row[i].owner->one(next);
    }
}
// One name, of two parameters and of four: the call of the second gives four.
NOINLINE int joined(int a, int b) { tell(); return hook(a, b, 1, 2) * 23; }
NOINLINE int joined(int a, int b, int c, int d) { tell(); return hook(a, b, c, d) * 29; }
EXPORT int call_joined(Row *row, int a, int b) {
    int more = row->used + a;
    row->used = more;
    return joined(more, b) + 1;
}
EXPORT int call_joined_four(Row *row, int a, int b) {
    int more = row->used + a;
    row->used = more;
    return joined(more, b, more + b, 7) + 1;
}
// By value, and of two prototypes after the link: nothing goes.
EXPORT int left_pair(Row *row, int a, int b) {
    int more = row->used + a;
    row->used = more;
    row->step = more * b;
    Pair p = {a, b};
    return row->owner->pair(p) + 1;
}
EXPORT int left_merged(Row *row, int a, int b) {
    int more = row->used * b;
    row->used = more;
    row->step = more + b;
    return merged(a) + merged_too(b, more);
}
// RDX holds one thing or another at the call, both by chance.
EXPORT void *left_join(Row *row, int a) {
    size_t size = 64;
    if (a > 7) size = (size_t)(row->used / 10);
    return make(size);
}
// Of two parameters by its prototype, and each hands the third register on as
// it came, on one way at least: past a call, round a loop, through a case, to
// a function of three and to a pointer. Called through a pointer to a
// function of three, each uses the third value.
typedef int (*Two)(int, int);
typedef int (*Three)(int, int, int);
NOINLINE int takes_three(int a, int b, int c) { tell(); return hook(a, b, c, 4) + 104; }
NOINLINE int past_if(int a, int b) { if (a) tell(); return ((Two)takes_three)(b, a); }
NOINLINE int past_call(int a, int b) { if (a) tell(); return ((Two)takes_three)(b, a) * 3; }
NOINLINE int past_else(int a, int b) { if (a > 5) level = b; else tell(); return ((Two)takes_three)(b, a) + 7; }
NOINLINE int past_loop(int a, int b) {
    int sum = 0;
    for (int i = 0; i < a; i++) sum += ((Two)takes_three)(b, i);
    return sum;
}
NOINLINE int past_switch(int a, int b) {
    switch (a) {
    case 1: tell(); break;
    case 2: level = 5; break;
    case 3: hook(1, 1, 1, 1); break;
    default: level = 3;
    }
    return ((Two)takes_three)(a, b) + 9;
}
NOINLINE int past_pointer(int a, int b) { return ((Two)hook)(b, a) + 11; }
#define GIVES(name) \
    EXPORT int gives_##name(Row *row, int a, int b) { \
        int more = row->used * b; \
        row->used = more; \
        return ((Three)past_##name)(a, b, more) + 1; \
    }
GIVES(if)
GIVES(call)
GIVES(else)
GIVES(loop)
GIVES(switch)
GIVES(pointer)
// Through a function of two that hands it on in turn; to the pointer a global
// of a function type holds, loaded and tested first; to an element of a table of
// such pointers, a fixed one and one by an index; to a member of a structure in
// a table.
extern "C" __declspec(dllexport) Three handler = 0;
extern "C" __declspec(dllexport) Three table[4] = {};
struct Entry { int id; Three run; };
extern "C" __declspec(dllexport) Entry entries[4] = {};
NOINLINE int past_chain(int a, int b) { if (b < 0) tell(); return past_if(a, b) + 13; }
NOINLINE int past_loaded(int a, int b) { if (a) tell(); if (handler) return ((Two)handler)(b, a) + 15; return 6; }
NOINLINE int past_element(int a, int b) { if (a) tell(); return ((Two)table[2])(b, a) + 17; }
NOINLINE int past_index(int a, int b) { if (b) tell(); return ((Two)table[a])(b, a) + 19; }
NOINLINE int past_entry(int a, int b) { if (b) tell(); return ((Two)entries[a].run)(b, a) + 21; }
GIVES(chain)
GIVES(loaded)
GIVES(element)
GIVES(index)
GIVES(entry)
// Its own third parameter, as it came.
EXPORT int gives_own(int a, int b, int c) { return ((Three)past_if)(a, b, c) + 1; }
