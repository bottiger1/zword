// Built without debug information: another (anonymous namespace)::An,
// { vptr; int lo; int hi; long c; }, whose virtual g() reads c as
// anon_x.cpp's An::h() does.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct An {
    virtual ~An() {}
    virtual long g() { return c; }
    virtual long k() { return lo * 3 + hi; }
    int lo = 1;
    int hi = 2;
    long c = 3;
};
}  // namespace
static An an_y;
ZW_EXPORT long use_an_y(int i) {
    An *p = &an_y;
    if (i) asm("" : "+r"(p));
    return p->g() + p->k();
}
