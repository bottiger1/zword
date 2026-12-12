// One of two units that each define their own Node in an anonymous
// namespace: { vptr; long long a; long long b; long long c; }. Its
// non-virtual peek() returns c at 0x18, as anon_v.cpp's virtual pick()
// does, so /OPT:ICF folds the two: the body is in anon_v's table but not
// in this one.
#define ZW_EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
static volatile int sink_u;
namespace {
struct Node {
    virtual ~Node() { sink_u = 1; }
    virtual long long get() { return a * 7 + b + c; }
    __declspec(noinline) long long peek();
    long long a = 1;
    long long b = 4;
    long long c = 2;
};
long long Node::peek() { return c; }
}
static Node node_u;
ZW_EXPORT long long use_node_u(int i) {
    Node *volatile p = &node_u;
    return p->get() + p->peek() + i;
}
