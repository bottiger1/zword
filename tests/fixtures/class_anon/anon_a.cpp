// Built with debug information: (anonymous namespace)::An is
// { vptr; long a; long c; }.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct An {
    virtual ~An() {}
    virtual long g() { return a + c; }
    long a = 1;
    long c = 2;
};
}  // namespace
static An an_a;
ZW_EXPORT long use_an_a(int i) {
    An *p = &an_a;
    if (i) asm("" : "+r"(p));
    return p->g();
}
