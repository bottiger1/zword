// Classes with a base that has no vtable, or one the image does not show,
// between bases that have one;
// data shaped like a table header for that base follows a class's only
// table. See README.md.
#include <stdint.h>
#include <typeinfo>
#define EXPORT extern "C" __attribute__((visibility("default")))

struct A {
    virtual int a() const;
    int x = 1;
};
struct B {
    virtual int b() const;
    int y = 2;
};
struct P {
    long p = 8;
    long q = 9;
};
int A::a() const { return x + 11; }
int B::b() const { return y + 12; }

// Q's group: its primary table (a, b, n), then the table for its B at
// 0x20; P, at 0x10, has none.
struct Q : A, P, B {
    int a() const override;
    int b() const override;
    virtual int n() const;
    int z = 3;
};
int Q::a() const { return z * 13 + x; }
int Q::b() const { return z * 14 + y; }
int Q::n() const { return z * 15 - x; }

// An interface: no table of its own is emitted.
struct I {
    virtual int i() const = 0;
};

// T's group: its primary table (a, i, t), then the table for its I at
// 0x10 and the one for its B at 0x18. Nothing in the image shows that I
// is dynamic; B is.
struct T : A, I, B {
    int a() const override;
    int i() const override;
    virtual int t() const;
    int v = 5;
};
int T::a() const { return v * 18 + x; }
int T::i() const { return v * 19 + y; }
int T::t() const { return v * 20 - x; }

// R's group is its primary table alone; P is at 0x10. The last vtable of
// the image.
struct R : A, P {
    int a() const override;
    virtual int r() const;
    int w = 4;
};
int R::a() const { return w * 16 + x; }
int R::r() const { return w * 17 - x; }

static Q qobj;
static T tobj;
static R robj;
static int twin(const int *p) { return p[6] * 23 + 4; }
// twin, then an offset-to-top word and R's typeinfo pointer, as a table of
// R for its P at 0x10 would start; twin is entered only through a pointer
// to the word after it. Aligned as R's table ends, so that it follows it
// with no gap.
__attribute__((aligned(8))) static const void *const shaped[] = {(const void *)&twin, (const void *)(intptr_t)-16,
                                     &typeid(R)};
static const void *const *volatile keep = shaped + 1;

EXPORT A *make(int i) { return i ? static_cast<A *>(&qobj) : &robj; }
EXPORT I *make_t() { return &tobj; }
EXPORT int run(A *p, B *q, int i) {
    return p->a() + q->b() + ((int (*)(const int *))keep[-1])(&i);
}
