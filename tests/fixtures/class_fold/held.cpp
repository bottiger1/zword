// One::get and Two::get read the 8 bytes at 0x8 and fold into one body
// that the tables of One and Two hold. The body is placed in their shared
// base Base, whose vtable is never emitted, and One and Two have no other
// code of their own (their destructors fold too): the body is all that
// lays them out.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
struct Base {
    virtual ~Base() {}
    virtual long get() = 0;
};
struct One : Base {
    long get() override { return o; }
    long o = 1;
};
struct Two : Base {
    long get() override { return t; }
    long t = 2;
};
static One one;
static Two two;
ZW_EXPORT long use_held(int i) {
    Base *a = &one, *b = &two;
    if (i) asm("" : "+r"(a), "+r"(b));
    return a->get() + b->get();
}
