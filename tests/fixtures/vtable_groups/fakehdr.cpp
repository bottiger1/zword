// A class with one table, followed by data shaped like a further table
// header of the same class. See README.md.
#include <stdint.h>
#include <typeinfo>
#define EXPORT extern "C" __attribute__((visibility("default")))

// The last vtable of the image.
struct X {
    virtual int p() const;
    virtual int q() const;
    int s = 6;
    int t = 7;
};
int X::p() const { return s * 20 + 1; }
int X::q() const { return t * 21 + 2; }

static X xobj;
struct W {
    void *vp;
    int s;
    int t;
};
// The same code as X::q: gold with --icf=all folds the two.
static int uw(const W *w) { return w->t * 21 + 2; }
// uw, then an offset-to-top word and X's typeinfo pointer, as a table of
// X for a base at 0x10 would start; uw is entered only through a pointer
// to the word after it.
static const void *const shaped[] = {(const void *)&uw, (const void *)(intptr_t)-16,
                                     &typeid(X)};
static const void *const *volatile keep = shaped + 1;

EXPORT X *make_x() { return &xobj; }
EXPORT int run(X *r, const W *w) {
    return r->p() + r->q() + ((int (*)(const W *))keep[-1])(w);
}
