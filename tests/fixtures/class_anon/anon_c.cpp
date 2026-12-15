// One of two units, both built with debug information, that each define
// their own Cell in an anonymous namespace: { vptr; long a; long c; }. The
// out-of-line non-virtual take() is named by a local symbol that the other
// unit's take() shares, but the two have their own code.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct Cell {
    virtual ~Cell() {}
    virtual long get() { return a * 5 + c; }
    __attribute__((noinline)) long take();
    long a = 1;
    long c = 2;
};
long Cell::take() { return a + c; }
}  // namespace
static Cell cell_c;
ZW_EXPORT long use_cell_c(int i) {
    Cell *p = &cell_c;
    if (i) asm("" : "+r"(p));
    return p->get() + p->take() + i;
}
