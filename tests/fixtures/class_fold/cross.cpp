// A method body the linker folds across classes that share no base.
// Plain::get and Side::get read the 8 bytes at 0x8 and compile to the same
// code; ld.lld --icf=all gives them one address. Side is the second base of
// Both, at 0x10, so Both's table for Side holds the body at 0x10: there it
// runs on a Both and reads 0x18. Plain's table holds it at 0x0.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
struct Plain {
    virtual ~Plain() {}
    virtual long get() { return p; }
    long p = 1;
};
struct Front {
    virtual ~Front() {}
    virtual long front() { return f[0] + f[1]; }
    int f[2] = {5, 6};
};
struct Side {
    virtual ~Side() {}
    virtual long get() { return s; }
    long s = 2;
};
struct Both : Front, Side {
    long front() override { return b + f[1]; }
    int b = 9;
};
static Plain plain;
static Both both;
ZW_EXPORT long use_cross(int i) {
    Plain *p = &plain;
    Side *s = &both;
    Front *f = &both;
    if (i) asm("" : "+r"(p), "+r"(s), "+r"(f));
    return p->get() + s->get() + f->front();
}
