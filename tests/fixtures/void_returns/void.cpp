// Results nobody reads, handed on through wrappers. The functions are
// external but hidden, so the compiler keeps their results (it may drop the
// result of an internal function) and the image exports none of them.
#define HIDDEN extern "C" __attribute__((visibility("hidden"), noinline))
#define EXPORT extern "C" __attribute__((visibility("default")))

__attribute__((visibility("hidden"))) volatile int g_sink, g_count, g_flag;

// First in the code, so that no header field that names the start of the
// code (a segment's address, the base of code) names one of the functions
// below.
EXPORT int first(int x) { return x * 5; }

// The innermost function computes a result.
HIDDEN int inner(int x) {
    g_sink = x;
    return x + 1;
}

// Hands inner's result on: call, a store, return.
HIDDEN int middle(int x) {
    int r = inner(x * 3);
    g_count = 0;
    return r;
}

// Declared void, but leaves middle's result in the return register.
HIDDEN void outer(int x) {
    middle(x);
    g_flag = 5;
}

// Tail-calls inner: its result is inner's.
HIDDEN int forward(int x) { return inner(x - 1); }

// A result that is read.
HIDDEN int legs(int x) {
    g_sink = x;
    return g_count * 4;
}

EXPORT int entry(int x) {
    outer(x);
    outer(x + 1);
    forward(x);
    g_count = 1;
    return 7;
}

EXPORT int count(int x) { return legs(x) + 1; }
