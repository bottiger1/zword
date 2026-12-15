// The third Cell: { vptr; short s; long c; }, with code of its own but
// for the destructor the linker folds with the other two.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))
namespace {
struct Cell {
    virtual ~Cell() {}
    virtual long get() { return s * 5 + c; }
    short s = 4;
    long c = 5;
};
}  // namespace
static Cell cell_e;
ZW_EXPORT long use_common_e(int i) {
    Cell *p = &cell_e;
    if (i) asm("" : "+r"(p));
    return p->get();
}
