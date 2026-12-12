// One of three units that each define their own Cell in an anonymous
// namespace, with different members and code: { vptr; long long a; long long c; }.
#define ZW_EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
static volatile int sink_p;
namespace {
struct Cell {
    virtual ~Cell() { sink_p = 1; }
    virtual long long get() { return a * 5 + c; }
    long long a = 1;
    long long c = 2;
};
}
static Cell cell_p;
ZW_EXPORT long long use_p(int i) { Cell *volatile p = &cell_p; return p->get() + i; }
