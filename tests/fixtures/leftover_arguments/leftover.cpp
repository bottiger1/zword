// Calls whose argument registers hold more than the call passes, and calls
// whose arguments only look like leftovers. Each function's comment says
// what the source passes. See build.sh.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define OUT extern "C" __declspec(noinline)
#define IN extern "C" __declspec(dllimport)
#else
#define API extern "C" __attribute__((visibility("default")))
#define OUT extern "C" __attribute__((noinline, noipa, visibility("hidden")))
#define IN extern "C"
#endif

typedef unsigned long long u64;

IN void sink(u64 value);
IN u64 many(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g);

struct Shape {
    virtual u64 area(u64 scale);
    virtual u64 with(u64 a, u64 b, const u64 *table);
    u64 field;
};

extern const u64 weights[8];
const u64 weights[8] = {3, 1, 4, 1, 5, 9, 2, 6};
volatile u64 state[16];

// Reads two parameters and no other register.
OUT void two(u64 a, u64 b) {
    state[0] = a;
    state[1] = b;
    state[2] = a ^ b;
}

// Takes three parameters and ignores the last.
OUT void ignores(u64 a, u64 b, u64 c) {
    state[3] = a;
    state[4] = b;
    state[5] = a + b;
}

// Reads all four.
OUT void four(u64 a, u64 b, u64 c, u64 d) {
    state[6] = a;
    state[7] = b;
    state[8] = c;
    state[9] = d;
}

// two(b, a): the third value is only tested.
API u64 read_before(u64 a, u64 b, u64 n) {
    u64 size = n * 3;
    if (size > 100)
        two(b, a);
    return a + size;
}

// two(first + 1, to): what is read to compute the arguments is none.
API u64 fill(const u64 *list, u64 to, u64 at) {
    u64 first = list[at];
    u64 last = list[at + 1];
    if (first >= last)
        return 0;
    two(first + 1, to);
    two(last + first, to);
    return state[at & 15];
}

// ignores(a, b, 77): a real argument, set for the call.
API void passes_ignored(u64 a, u64 b) {
    ignores(a, b, 77);
}

// ignores(a, b, n) twice: n is read before one call and set for the other.
API void passes_ignored_twice(u64 a, u64 b, u64 n) {
    if (n * 3 > 100)
        ignores(b, a, n * 3);
    ignores(a, b, 78);
}

// four(a, b, c, d), handed on.
API void forwards(u64 a, u64 b, u64 c, u64 d) {
    four(a, b, c, d);
}

// ignores(a, b, c), handed on.
API void forwards_ignored(u64 a, u64 b, u64 c) {
    ignores(a, b, c);
}

// s->with(a, b, weights): a table's address as a real fourth argument.
API u64 passes_table(Shape *s, u64 a, u64 b) {
    return s->with(a, b, weights) + 1;
}

// s->area(a).
API u64 plain_virtual(Shape *s, u64 a) {
    return s->area(a) + 1;
}

// A dense switch right before a call: s->area(v), two(v, k).
API u64 after_switch(Shape *s, u64 k, u64 v) {
    switch (k) {
    case 0: v = v * 7; break;
    case 1: v = v ^ 0x55; break;
    case 2: sink(v); break;
    case 3: v = v - k * 9; break;
    case 4: v = ~v; break;
    case 5: v = v << 3; break;
    case 6: sink(k); v = 1; break;
    default: return 0;
    }
    two(v, k);
    return s->area(v) + 1;
}

// Seven parameters, three of them on the stack (Microsoft x64), one
// (System V).
OUT u64 seven(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g) {
    state[10] = a + b;
    state[11] = c + d;
    return state[12] = e + f + g;
}

// Hands its parameters on to code the image does not show.
typedef void (*Release)(u64);
Release volatile release_hook;

OUT void release(u64 p) {
    release_hook(p);
}

API void release_after(u64 p) {
    u64 r = seven(p, 2, 3, 4, 5, 6, 7);
    release(r);
    sink(1);
}

typedef void (*Release5)(u64, u64, u64, u64, u64);
Release5 volatile release5_hook;

OUT void release5(u64 a, u64 b, u64 c, u64 d, u64 e) {
    release5_hook(a, b, c, d, e);
}

// release5(r, 2, 3, 4, 5): five arguments, four registers set.
API void release5_after(u64 p) {
    u64 r = seven(p, 2, 3, 4, 5, 6, 7);
    release5(r, 2, 3, 4, 5);
    sink(1);
}

// The same with the cases' code taking every register but one: s->area(k).
API u64 switch_then_virtual(Shape *s, u64 k) {
    switch (k) {
    case 0: state[0] = 7; break;
    case 1: state[1] = 0x55; break;
    case 2: state[2] = 3; break;
    case 3: state[5] = 9; break;
    case 4: state[1] = 4; break;
    case 5: state[9] = 3; break;
    case 6: state[7] = 1; break;
    }
    return s->area(k) + 1;
}

// Copies n bytes with a loop the caller cannot see into.
OUT u64 count_bytes(const char *from, char *to, u64 n) {
    u64 sum = 0;
    for (u64 i = 0; i < n; i++) {
        to[i] = from[i];
        sum += from[i];
    }
    return sum;
}

// count_bytes(from, to, n - 8): the size read before the call is none.
API u64 sized(const char *from, char *to, const u64 *n) {
    u64 size = *n;
    if (size < 64)
        return 0;
    return count_bytes(from, to, 8) + size;
}

u64 Shape::area(u64 scale) { return field * scale; }
u64 Shape::with(u64 a, u64 b, const u64 *table) { return field + a + b + table[1]; }

#ifdef _MSC_VER
#include <stdarg.h>
#else
#include <stdarg.h>
#endif

// Variadic: every register may be read.
OUT u64 sum(int count, ...) {
    va_list list;
    u64 total = 0;
    va_start(list, count);
    while (count-- > 0)
        total += va_arg(list, u64);
    va_end(list);
    return total;
}

// sum(3, a, b, *p): *p is read before the call and is an argument.
API u64 variadic(u64 a, u64 b, const u64 *p) {
    u64 last = *p;
    if (last == 0)
        return 0;
    return sum(3, a, b, last);
}

// Shape::area and Shape::with are reached only through this object.
API Shape *make() {
    static Shape shape;
    return &shape;
}

// A frame of more than a page: MSVC calls its stack probe, which takes the
// size in rax and no argument.
API u64 big_frame(u64 a, u64 b, u64 c) {
    volatile char room[9000];
    room[a & 0xfff] = (char)b;
    return room[b & 0xfff] + c;
}
