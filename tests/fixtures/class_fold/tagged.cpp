// A class with an ABI tag: its RTTI and member symbols spell
// Mark[abi:tg], and its debug information names it Mark.
// { vptr; long a; int b; }.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
struct [[gnu::abi_tag("tg")]] Mark {
    virtual ~Mark() {}
    virtual long get() { return a + b; }
    long a = 10;
    int b = 11;
};
static Mark mark;
ZW_EXPORT long use_tagged(int i) {
    Mark *p = &mark;
    if (i) asm("" : "+r"(p));
    return p->get();
}
