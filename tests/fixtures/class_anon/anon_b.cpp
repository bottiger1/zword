// Built without debug information: another (anonymous namespace)::An,
// { vptr; int lo; int hi; long c; }.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct An {
    virtual ~An() {}
    virtual long g() { return lo * 3 + hi + c; }
    int lo = 1;
    int hi = 2;
    long c = 3;
};
}  // namespace
static An an_b;
ZW_EXPORT long use_an_b(int i) {
    An *p = &an_b;
    if (i) asm("" : "+r"(p));
    return p->g();
}
