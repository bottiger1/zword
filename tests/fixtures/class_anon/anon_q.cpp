// The second unit: { vptr; int lo; int hi; long long c; }.
#define ZW_EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
static volatile int sink_q;
namespace {
struct Cell {
    virtual ~Cell() { sink_q = 2; }
    virtual long long get() { return lo * 9 + hi + c; }
    int lo = 1;
    int hi = 2;
    long long c = 3;
};
}
static Cell cell_q;
ZW_EXPORT long long use_q(int i) { Cell *volatile p = &cell_q; return p->get() + i; }
