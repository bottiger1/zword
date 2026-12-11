// A vtable followed by data shaped like a table header of another class.
// See README.md.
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
struct Y : A, B {
    int b() const override;
};
int Y::b() const { return y * 22 + 3; }
// The last vtable of the image.
struct X {
    virtual int p() const;
    virtual int q() const;
    int s = 6;
};
int X::p() const { return s * 20 + 1; }
int X::q() const { return s * 21 + 2; }

static X xobj;
static Y yobj;
static int twin(const int *p) { return p[6] * 23 + 4; }
// Y's typeinfo after an offset-to-top word, as a table of Y for its base
// at 0x10 would start.
static const void *const shaped[] = {(const void *)(intptr_t)-16, &typeid(Y),
                                     (const void *)&twin};
static const void *const *volatile keep = shaped;

EXPORT A *make_y() { return &yobj; }
EXPORT X *make_x() { return &xobj; }
EXPORT int run(A *p, X *r, int i) {
    return p->a() + r->p() + r->q() + ((int (*)(const int *))keep[2])(&i);
}
