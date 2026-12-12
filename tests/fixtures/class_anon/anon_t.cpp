// The other unit's Cell: { vptr; int lo; int hi; long long c; }. take() is
// byte for byte anon_s.cpp's; get() differs.
#define ZW_EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
static volatile int sink_t;
namespace {
struct Cell {
    virtual ~Cell() { sink_t = 2; }
    virtual long long get() { return lo * 9 + hi + c; }
    __declspec(noinline) long long take();
    int lo = 1;
    int hi = 2;
    long long c = 3;
};
long long Cell::take() { return c; }
}
static Cell cell_t;
ZW_EXPORT long long use_cell_t(int i) {
    Cell *volatile p = &cell_t;
    return p->get() + p->take() + i;
}
