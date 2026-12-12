// The other unit's Node: { vptr; int lo; int hi; long long b;
// long long c; }. Its virtual pick() is byte for byte anon_u.cpp's peek().
#define ZW_EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
static volatile int sink_v;
namespace {
struct Node {
    virtual ~Node() { sink_v = 2; }
    virtual long long pick() { return c; }
    virtual long long get() { return lo * 11 + hi + b * 3 + c; }
    int lo = 1;
    int hi = 2;
    long long b = 5;
    long long c = 3;
};
}
static Node node_v;
ZW_EXPORT long long use_node_v(int i) {
    Node *volatile p = &node_v;
    return p->pick() + p->get() + i;
}
