// The other unit's Cell: { vptr; int lo; int hi; long c; }.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct Cell {
    virtual ~Cell() {}
    virtual long get() { return lo * 9 + hi + c; }
    __attribute__((noinline)) long take();
    int lo = 1;
    int hi = 2;
    long c = 3;
};
long Cell::take() { return lo - hi + c; }
}  // namespace
static Cell cell_d;
ZW_EXPORT long use_cell_d(int i) {
    Cell *p = &cell_d;
    if (i) asm("" : "+r"(p));
    return p->get() + p->take() + i;
}
