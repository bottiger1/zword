// The second Cell: { vptr; int lo; int hi; long c; }. Its get() is
// common_c.cpp's.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct Cell {
    virtual ~Cell() {}
    virtual long get() { return c; }
    int lo = 1;
    int hi = 2;
    long c = 3;
};
}  // namespace
static Cell cell_d;
ZW_EXPORT long use_common_d(int i) {
    Cell *p = &cell_d;
    if (i) asm("" : "+r"(p));
    return p->get();
}
