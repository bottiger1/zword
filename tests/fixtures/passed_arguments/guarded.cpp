// Callees of two parameters by their prototype that hand a third register on as
// it came: through a pointer that Control Flow Guard calls, and to a variadic
// function whose format has characters of two bytes. Build with
// ./build.sh msvc (/guard:cf).
#include <stdarg.h>
#include <stddef.h>
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)
#define DATA extern "C" __declspec(dllexport)
typedef int (*Two)(int, int);
typedef int (*Three)(int, int, int);

extern "C" int _fltused = 0;
DATA int (*hook)(int, int, int, int) = 0;
DATA int (*sink)(const wchar_t *, va_list) = 0;
DATA int level = 0;
DATA Three handler = 0;
DATA Three table[4] = {};
struct Entry { int id; Three run; };
DATA Entry entries[4] = {};
DATA Two pairs[4] = {};
DATA void *unknown = 0;
// Offsets from the start of the image, or from a function, and half an address.
extern "C" char __ImageBase;
DATA int offset = 0;
DATA int offsets[4] = {};
DATA unsigned low = 0;

// What the C runtime has: the two pointers the loader writes, and the load
// configuration that says where they are (at 112 and 120).
static void looked_at(void *) {}
extern "C" void (*__guard_check_icall_fptr)(void *) = looked_at;
extern "C" void *__guard_dispatch_icall_fptr = 0;
struct LoadConfig { unsigned size; unsigned head[27]; void *check, *dispatch; void *rest[24]; };
extern "C" extern const LoadConfig _load_config_used = {
    sizeof(LoadConfig), {}, &__guard_check_icall_fptr, &__guard_dispatch_icall_fptr, {}};

NOINLINE void tell() { if (level < 0) hook(9, 9, 9, 9); }
NOINLINE int say(const wchar_t *format, ...) {
    va_list list;
    va_start(list, format);
    return sink(format, list) + 1;
}

NOINLINE int past_loaded(int a, int b) { if (a) tell(); if (handler) return ((Two)handler)(b, a) + 5; return 6; }
NOINLINE int past_tail(int a, int b) { if (a) tell(); if (handler) return ((Two)handler)(b, a); return 8; }
NOINLINE int past_element(int a, int b) { if (a) tell(); return ((Two)table[2])(b, a) + 7; }
NOINLINE int past_entry(int a, int b) { if (b) tell(); return ((Two)entries[1].run)(b, a) + 9; }
NOINLINE int past_kept(int a, int b) { Three run = handler; if (a) tell(); return ((Two)run)(b, a) + 11; }
NOINLINE int past_untyped(int a, int b) { if (a) tell(); return ((Two)unknown)(b, a) + 13; }
NOINLINE int past_chain(int a, int b) { if (b < 0) tell(); return past_element(a, b) + 15; }
NOINLINE int past_format(int a, int b) { if (a) tell(); return say(L"%d %d", b) + 17; }
NOINLINE int past_wide(int a, int b) { if (b < 0) tell(); return past_format(a, b) + 19; }
NOINLINE int past_based(int a, int b) { if (a) tell(); return ((Two)(&__ImageBase + offset))(b, a) + 27; }
NOINLINE int past_offsets(int a, int b) { if (a) tell(); return ((Two)(&__ImageBase + offsets[b & 3]))(b, a); }
NOINLINE int two(int a, int b) { return hook(a, b, 1, 2) + 29; }
NOINLINE int past_beside(int a, int b) { if (a) tell(); return ((Two)((char *)two + offset))(b, a) + 31; }
NOINLINE int past_low(int a, int b) { if (a) tell(); return ((Two)(size_t)low)(b, a) + 33; }
// These take two: the pointer is to a function of two, and the format asks for
// one value.
NOINLINE int past_pair(int a, int b) { if (a) tell(); return pairs[1](b, a) + 21; }
NOINLINE int past_short(int a, int b) { if (a) tell(); return say(L"%d", b) + 23; }
NOINLINE int past_brief(int a, int b) { if (b < 0) tell(); return past_short(a, b) + 25; }

#define GIVES(name) \
    EXPORT int gives_##name(int a, int b) { \
        int more = b * 3; \
        level = more; \
        return ((Three)past_##name)(a, b, more) + 1; \
    }
GIVES(loaded)
GIVES(tail)
GIVES(element)
GIVES(entry)
GIVES(kept)
GIVES(untyped)
GIVES(chain)
GIVES(wide)
GIVES(based)
GIVES(offsets)
GIVES(beside)
GIVES(low)
// `more` is in R8 by chance.
#define LEAVES(name) \
    EXPORT int leaves_##name(int a, int b, int c) { \
        int more = b * 3; \
        level = more; \
        return past_##name(a, b) + more; \
    }
LEAVES(pair)
LEAVES(brief)
