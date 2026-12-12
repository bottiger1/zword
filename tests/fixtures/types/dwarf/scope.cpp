// Names that agree on their first thousands of bytes: two types under six
// nested namespaces of 384 bytes each (the scope alone passes 2,048 bytes),
// and two instances of one template over a 131,072-byte identifier (past
// 64 KiB). Identifiers are built by doubling with token pasting.
#define CAT(a, b) a##b
#define D(x) CAT(x, x)
#define D7(x) D(D(D(D(D(D(D(x)))))))
#define D17(x) D7(D7(D(D(D(x)))))
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))

namespace D7(nsa) { namespace D7(nsb) { namespace D7(nsc) {
namespace D7(nsd) { namespace D7(nse) { namespace D7(nsf) {
struct S1 { struct Leaf { long a; }; };
struct S2 { struct Leaf { long x[4]; int tag; }; };
} } } } } }
#define DEEP D7(nsa)::D7(nsb)::D7(nsc)::D7(nsd)::D7(nse)::D7(nsf)

ZW_EXPORT long leaf1(DEEP::S1::Leaf *p) { return p->a; }
ZW_EXPORT long leaf2(DEEP::S2::Leaf *p) { return p->x[3] + p->tag; }

struct D17(b) { char c; };
template <class T, class U> struct R { U v; T *t; };
ZW_EXPORT long rx_i(R<D17(b), int> *r) { return r->v; }
ZW_EXPORT long rx_d(R<D17(b), double> *r) { return (long)r->v; }
