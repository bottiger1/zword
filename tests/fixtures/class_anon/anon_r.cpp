// The third unit, compiled without debug information: { vptr; short s; long long c; }.
#define ZW_EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
static volatile int sink_r;
namespace {
struct Cell {
    virtual ~Cell() { sink_r = 3; }
    virtual long long get() { return s * 7 - c; }
    short s = 1;
    long long c = 4;
};
}
static Cell cell_r;
ZW_EXPORT long long use_r(int i) { Cell *volatile p = &cell_r; return p->get() + i; }
