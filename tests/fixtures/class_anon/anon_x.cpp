// Built with debug information: (anonymous namespace)::An is
// { vptr; long a; long c; }, with an out-of-line h() whose code is the
// same as the virtual g() of anon_y.cpp's An: an identical-code-folding
// link gives both one address.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct An {
    virtual ~An() {}
    virtual long g() { return a * 7; }
    __attribute__((noipa)) long h();
    long a = 1;
    long c = 2;
};
long An::h() { return c; }
}  // namespace
static An an_x;
ZW_EXPORT long use_an_x(int i) {
    An *p = &an_x;
    if (i) asm("" : "+r"(p));
    return p->g() + p->h();
}
