// A base no table of its own holds: Root's vtable is never emitted, since
// no Root is built. Left::get and Right::get read the 8 bytes at 0x8 and
// fold into one body that Left's and Right's tables hold, so the body is
// placed in their shared base Root, which none of its methods lays out a
// field of.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
struct Root {
    virtual ~Root() {}
    virtual long get() = 0;
};
struct Left : Root {
    long get() override { return l; }
    long l = 1;
};
struct Right : Root {
    long get() override { return r; }
    long r = 2;
};
static Left left;
static Right right;
ZW_EXPORT long use_shared(int i) {
    Root *a = &left, *b = &right;
    if (i) asm("" : "+r"(a), "+r"(b));
    return a->get() + b->get();
}
