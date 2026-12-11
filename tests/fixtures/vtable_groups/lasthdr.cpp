// A class with two tables; data shaped like a third table header of the
// class follows the second. See README.md.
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
int A::a() const { return x + 11; }
int B::b() const { return y + 12; }

// M's group: its primary table (a, b, m), then the table for its B at
// 0x10, the last vtable of the image.
struct M : A, B {
    int a() const override;
    int b() const override;
    virtual int m() const;
    int z = 3;
};
int M::a() const { return z * 13 + x; }
int M::b() const { return z * 14 + y; }
int M::m() const { return z * 15 - x; }

static M mobj;
static int twin(const int *p) { return p[6] * 23 + 4; }
// twin, then an offset-to-top word and M's typeinfo pointer, as a table
// of M for a base at 0x20 would start; twin is entered only through a
// pointer to the word after it.
static const void *const shaped[] = {(const void *)&twin, (const void *)(intptr_t)-32,
                                     &typeid(M)};
static const void *const *volatile keep = shaped + 1;

EXPORT A *make() { return &mobj; }
EXPORT int run(A *p, B *q, int i) {
    return p->a() + q->b() + ((int (*)(const int *))keep[-1])(&i);
}
