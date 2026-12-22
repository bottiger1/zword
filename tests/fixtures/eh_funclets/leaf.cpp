// A destructor without unwind data that only cleanup funclets reach: both
// callers end in a call that does not return, so neither destroys its
// object itself. PAD sets the length of the constructor, and so the padding
// between it and the destructor; EDIT changes only the destructor.
#include <intrin.h>
#include <stdlib.h>
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)

volatile int sink, total;

template <int N> __forceinline void nops() { __nop(); nops<N - 1>(); }
template <> __forceinline void nops<0>() {}

NOINLINE void record(int n);

struct Leaf {
    int value;
    NOINLINE Leaf(int n) : value(n) { record(n); nops<PAD>(); }
    NOINLINE ~Leaf();
};

NOINLINE Leaf::~Leaf()
{
#if EDIT
    sink -= value;
#else
    sink += value;
#endif
}

NOINLINE void may_throw(int n)
{
    if (n == 7)
        throw n;
    sink = n;
}

[[noreturn]] NOINLINE void leave(int n)
{
    sink = n;
    abort();
}

EXPORT void first(int n)
{
    Leaf leaf(n);
    may_throw(n);
    leave(n + 10);
}

EXPORT void second(int n)
{
    Leaf leaf(n);
    may_throw(n);
    leave(n + 20);
}

NOINLINE void record(int n)
{
    if (n > 100)
        abort();
    total += n;
}
