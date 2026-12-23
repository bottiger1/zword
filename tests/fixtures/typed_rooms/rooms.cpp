// Objects whose callees say less than there is: a header at the front of a
// larger object, a constructor that runs for a base, and arguments a callee
// hands on to code its prototype says nothing about.
#include <stdarg.h>
#include <stdint.h>

#if defined(_MSC_VER)
#define NOINLINE __declspec(noinline)
#define API extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define NOINLINE __attribute__((noipa))
#define API extern "C" __attribute__((noipa))
#endif

struct Head { int32_t kind; int32_t length; };
struct Letter { Head head; char body[56]; };
struct Plant { int32_t age; int32_t size; NOINLINE Plant() { age = 1; size = 2; } };
struct Tree : Plant { int64_t rings; int64_t height; NOINLINE void grow() { rings = age * 3; height = size ^ 5; } };

API void start(Head *h, int kind) { h->kind = kind; h->length = kind * 2; }
API void fill(void *p, int n) { for (int i = 0; i < n; i++) ((volatile char *)p)[i] = i; }
API int64_t mail(const void *p, int n) { int64_t s = 0; for (int i = 0; i < n; i++) s = s * 3 + ((const volatile char *)p)[i]; return s; }
API int64_t total(const Tree *t) { return t->age + t->size * 3 + t->rings * 5 + t->height; }

// 0x40 bytes are written, and `Head` has 8.
API int64_t post() { Letter l; fill(&l, sizeof l); start(&l.head, 3); l.head.length = sizeof l; return mail(&l, sizeof l); }
// Only a constructor of `Plant` runs for the `Tree`.
API int64_t plant() { Tree t; t.grow(); t.age = 7; return total(&t); }

volatile int64_t counted;
API int64_t times(int64_t a, int64_t b) { counted = counted + 1; return a * b; }
API int64_t passes(int64_t a, int64_t b) { return times(a, b); }
API int64_t passed(int64_t a, int64_t b) { return passes(a + 1, b * 2) + 1; }

// A function called with more than it is declared to take, which it hands on.
typedef int64_t (*Any)();
typedef int64_t (*Two)(int64_t, int64_t);
Any hook = 0;
API int64_t call_hook() { return hook(); }
API int64_t hooked(int64_t a, int64_t b) { hook = (Any)times; return ((Two)call_hook)(a + 1, b * 2) + 1; }

API int64_t sum(int n, ...) { va_list v; va_start(v, n); int64_t s = 0; while (n-- > 0) s += va_arg(v, int64_t); va_end(v); return s; }
API int64_t summed(int64_t a, int64_t b) { return sum(3, a, b, (int64_t)7); }
