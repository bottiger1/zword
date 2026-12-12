// One of two units that each define their own Cell in an anonymous
// namespace: { vptr; long long a; long long c; }. take() returns c at 0x10,
// as anon_t.cpp's does, so /OPT:ICF folds the two into one body.
#define ZW_EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
static volatile int sink_s;
namespace {
struct Cell {
    virtual ~Cell() { sink_s = 1; }
    virtual long long get() { return a * 5 + c; }
    __declspec(noinline) long long take();
    long long a = 1;
    long long c = 2;
};
long long Cell::take() { return c; }
}
static Cell cell_s;
ZW_EXPORT long long use_cell_s(int i) {
    Cell *volatile p = &cell_s;
    return p->get() + p->take() + i;
}
