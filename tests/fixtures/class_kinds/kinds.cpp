// Built with debug information: U<1l> and the classes the tests declare
// wrong types for.
#include "kinds.h"

#define ZW_EXPORT __attribute__((visibility("default")))
#define ZW_NOINLINE __attribute__((noinline))

// A float member read as a float.
struct Fl {
    virtual ~Fl() {}
    virtual long get() { return (long)(f * 2.0f); }
    float f = 1.5f;
    int g = 0;
};

// A long read before the object's start (an object placed after a header).
struct Back {
    virtual ~Back() {}
    virtual long get() { return ((long *)this)[-1] + v; }
    long v = 9;
};

struct Holder {
    long h = 100;
    Back back;
};

template struct U<1l>;

static Fl fl;
static Holder holder;
static U<1l> ul;

extern "C" ZW_EXPORT long entry_long(int i) { return fl.get() + holder.back.get() + ul.g() + i; }
