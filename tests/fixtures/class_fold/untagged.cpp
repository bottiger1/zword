// Another unit's Mark, without the tag and with another layout:
// { vptr; int lo; int hi; long c; }. Its debug information names it Mark
// too.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
struct Mark {
    virtual ~Mark() {}
    virtual long get() { return lo * 3 + hi + c; }
    int lo = 1;
    int hi = 2;
    long c = 3;
};
static Mark mark_plain;
ZW_EXPORT long use_untagged(int i) {
    Mark *p = &mark_plain;
    if (i) asm("" : "+r"(p));
    return p->get();
}
