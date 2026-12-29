// Calls of variadic functions whose format string says what they take.
// Build with ./build.sh msvc.
#include <stdarg.h>
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)

extern "C" int _fltused = 0;
extern "C" __declspec(dllexport) void (*sink)(int, const char *, va_list) = 0;
extern "C" __declspec(dllexport) int level = 0;

NOINLINE void say(const char *format, ...) {
    va_list list;
    va_start(list, format);
    sink(0, format, list);
}
NOINLINE void say_at(int at, const char *format, ...) {
    va_list list;
    va_start(list, format);
    sink(at, format, list);
}
// Its last parameter before the rest is no format of the function `join`.
NOINLINE int join(int count, ...) {
    va_list list;
    va_start(list, count);
    sink(count, 0, list);
    return level;
}

struct Thing {
    int kind;
    const char *name;
    float size;
};

// Each conversion takes one argument, `*` one more, `%%` none.
EXPORT int five(Thing *t, int a, const char *b) {
    say_at(2, "%d: %s of %s, %d\n", a, b, t->name, t->kind);
    return ++level;
}
EXPORT int stars(Thing *t, int a, const char *b) {
    say("%*d|%.*s|%d%%\n", t->kind, a, a + 1, b, a + 2);
    return ++level;
}
EXPORT int number(Thing *t, int a) {
    say("%3.2f: %d %s\n", t->size, a, t->name);
    return ++level;
}
EXPORT int looked_at(Thing *t, int a, int b) {
    if (a > 3 && b < 9) say("%d and %d\n", a, b);
    return ++level;
}
// No conversion: the registers after the format hold what they held.
EXPORT int plain(Thing *t, int a, int b) {
    if (a > 3 && b < 9 && t->kind) say("done\n");
    return ++level;
}
EXPORT int percent(Thing *t, int a, int b) {
    if (a > 3 && b < 9 && t->kind) say("100%%\n");
    return ++level;
}
EXPORT int plain_at(Thing *t, int a, int b, int c) {
    if (a > 3 && b < 9 && c != 5 && t->kind) say_at(1, "done\n");
    return ++level;
}
// One conversion, and a register left over after it.
EXPORT int one(Thing *t, int a, int b, int c) {
    if (b > 3 && c < 9 && t->kind) say("got %d\n", a);
    return ++level;
}
// The format is chosen: neither says how many there are.
EXPORT int chosen(Thing *t, int a, int b) {
    say(a > 3 ? "%d and %d\n" : "none\n", a, b);
    return ++level;
}
EXPORT int joined(Thing *t, int a, int b) {
    return join(2, a, b, t->name) + 1;
}
// The call is given what its format does not take.
EXPORT int too_many(Thing *t, int a) {
    say("only %d\n", a, t->name, t->kind + 1);
    return ++level;
}
// The text has a value of 32 bits where the code passes 64.
EXPORT int widened(Thing *t, int a, int b) {
    say_at(2, "%d %d %I64d %d\n", a, b, (__int64)a, b);
    return ++level;
}
EXPORT int nothing(Thing *t, int a, int b) {
    say_at(2, "%d %d %s %d\n", a, b, (const char *)0, b);
    return ++level;
}
EXPORT int counted(Thing *t, int a, int b) {
    say_at(2, "%d %d %lld %d\n", a, b, 5LL, b);
    return ++level;
}
EXPORT int wide(Thing *t, int a, int b, __int64 c) {
    say_at(2, "%d %d %I64d %s\n", a, b, c, t->name);
    return ++level;
}
