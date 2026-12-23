/* What RAX holds after a call of a function that returns nothing. `note`
 * leaves RAX alone, and so does `spin` under MSVC (GCC unrolls its loop and
 * leaves RDX alone), so a compiler that knows it may keep a value there over
 * the call. The others overwrite it, on one path only (`cold`), in a function
 * they call (`outer`), or call through a pointer (`through`): no compiler
 * keeps a value in RAX over them, and what is there afterwards is what they
 * left. The functions named `after_...` return exactly that: C lets a
 * function that returns a value end without one. The ones named `keep_...`
 * return a value of their own that is read before the call: `keep_early`
 * beside another return, `keep_half` over a function whose own result is a
 * float, in XMM0. */
#ifdef _MSC_VER
int _fltused;
#pragma warning(disable : 4716)
#define NOINLINE __declspec(noinline)
#define EXPORT __declspec(dllexport)
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))
#endif

struct pool {
    int index;
    int count;
};

volatile int total;
volatile double fraction;
volatile int table[8];
void (*volatile hook)(int);

static NOINLINE void note(int n) {
    total = n;
}

static NOINLINE void spin(int n) {
    for (; n > 0; n--) total = n;
}

static NOINLINE void cold(int n) {
    total = n;
    if (n == 77) total = table[total & 7] + 1;
}

static NOINLINE void outer(int n) {
    cold(n + 1);
    total = 5;
}

static NOINLINE void through(int n) {
    hook(n);
    total = 6;
}

static NOINLINE double half(int n) {
    total = n;
    return n * 0.5;
}

EXPORT int after_note(struct pool *p) {
    p->count = 1;
    note(p->index);
}

EXPORT int after_cold(struct pool *p) {
    p->count = 2;
    cold(p->index);
}

EXPORT int after_outer(struct pool *p) {
    p->count = 3;
    outer(p->index);
}

EXPORT int after_through(struct pool *p) {
    p->count = 4;
    through(p->index);
}

EXPORT int keep_note(struct pool *p) {
    int index = p->index;
    p->index = 9;
    note(3);
    return index;
}

EXPORT int keep_spin(struct pool *p, int c) {
    int index = p->index;
    p->index = 9;
    spin(c);
    return index;
}

EXPORT struct pool *keep_pool(struct pool *p) {
    spin(p->index);
    return p;
}

EXPORT int keep_cold(struct pool *p) {
    int index = p->index;
    p->index = 9;
    cold(3 + p->count);
    return index;
}

EXPORT int keep_outer(struct pool *p) {
    int index = p->index;
    p->index = 9;
    outer(3);
    return index;
}

EXPORT int keep_through(struct pool *p) {
    int index = p->index;
    p->index = 9;
    through(3);
    return index;
}

EXPORT int keep_early(struct pool *p, int c) {
    int index = p->index + 1;
    if (c == 5) return 0;
    note(p->count);
    return index;
}

EXPORT int keep_half(struct pool *p, int c) {
    int index = p->index;
    p->index = 9;
    fraction = half(c);
    return index;
}

EXPORT int keep_unused(struct pool *p, int c) {
    int index = p->index;
    p->index = 9;
    half(c);
    return index;
}
