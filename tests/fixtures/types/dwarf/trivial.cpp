// 8-byte classes that declare nothing themselves but are not trivial for
// the purpose of calls through a member, a base or a copy constructor:
// the Itanium C++ ABI returns them in memory, their address in RDI.
// Synthetic names only.
#define NI __attribute__((noinline, visibility("default")))
struct Inner {
    int x;
    ~Inner();
};
Inner::~Inner() { x = 0; }
struct Copyable {
    int x;
    Copyable(const Copyable &other);
    Copyable(int v) : x(v) {}
};
Copyable::Copyable(const Copyable &other) : x(other.x + 1) {}
struct ByMember {
    Inner a;
    int b;
};
struct ByBase : Inner {
    int b;
};
struct ByCopy {
    Copyable c;
    int b;
};
struct Flat {
    int a, b;
};
int seen_first, seen_second;
NI ByMember make_by_member(int p, int q) {
    seen_first = p;
    seen_second = q;
    return ByMember{{p}, q};
}
NI ByBase make_by_base(int p, int q) {
    seen_first = p;
    seen_second = q;
    return ByBase{{p}, q};
}
NI ByCopy make_by_copy(int p, int q) {
    seen_first = p;
    seen_second = q;
    return ByCopy{{p}, q};
}
NI Flat make_flat(int p, int q) {
    seen_first = p;
    seen_second = q;
    return Flat{p, q};
}
