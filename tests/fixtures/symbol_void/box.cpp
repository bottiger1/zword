// Functions whose Itanium symbols say they return nothing, each leaving a
// value in RAX: a constructor and a destructor that end with a call whose
// result they drop, a deleting destructor that tail-calls operator
// delete, and a function template whose symbol encodes its void result.
// `relay` returns what a tail call of the template leaves. `strlen` makes
// the C library a dependency of the build linked against it. The exported
// `drop` ends with a tail call of `operator delete`, an import, and the
// exported `span` with one of `strlen`, which returns a value.
#include <stddef.h>

#define HIDDEN __attribute__((visibility("hidden"), noinline))
#define EXPORT __attribute__((visibility("default")))

extern "C" size_t strlen(const char *text);
void operator delete(void *pointer, size_t size) noexcept;
inline void *operator new(size_t, void *place) noexcept { return place; }

__attribute__((visibility("hidden"))) volatile long g_total;
__attribute__((visibility("hidden"))) const char *volatile g_name = "box";
alignas(16) __attribute__((visibility("hidden"))) char g_space[32];

HIDDEN long note(long value) {
    g_total = g_total + value;
    return g_total;
}

struct Box {
    long size;
    Box(long n);
    virtual ~Box();
};

// Exported: its callers are not all in the image.
EXPORT __attribute__((noinline)) Box::Box(long n) : size(n) {
    note(n);
}

HIDDEN Box::~Box() {
    note(size);
}

template <typename T> HIDDEN void keep(T *slot, T value) {
    *slot = value;
    note(value);
}

extern "C" HIDDEN void relay(long *slot, long value) {
    keep<long>(slot, value);
}

extern "C" EXPORT long entry(long n) {
    Box *box = new (g_space) Box(n);
    delete box;
    long slot = 0;
    relay(&slot, n);
    return slot + strlen(g_name);
}

extern "C" EXPORT void drop(void *pointer) {
    g_total = 1;
    operator delete(pointer, 8);
}

extern "C" EXPORT size_t span(const char *text) {
    g_total = 2;
    return strlen(text);
}
