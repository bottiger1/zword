// One of three units, each with its own (anonymous namespace)::Cell and a
// trivial destructor; ld.lld --icf=all folds the three destructors into one
// body that every Cell's table holds. This Cell's get() reads 0x10 as
// common_d.cpp's does, and the two fold too. { vptr; long a; long c; }.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct Cell {
    virtual ~Cell() {}
    virtual long get() { return c; }
    long a = 1;
    long c = 2;
};
}  // namespace
static Cell cell_c;
ZW_EXPORT long use_common_c(int i) {
    Cell *p = &cell_c;
    if (i) asm("" : "+r"(p));
    return p->get();
}
