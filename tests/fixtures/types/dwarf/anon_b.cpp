// Here `Pair` holds a member whose destructor is defined in another unit,
// so it comes back in memory, its address in RDI. Synthetic names only.
#define NI __attribute__((noinline, visibility("default")))
struct Owned { int x; ~Owned(); };
namespace { struct Pair { Owned a; int b; }; }
extern int seen_first, seen_second;
NI Pair make_pair_b(int p, int q) { seen_first = p; seen_second = q; return Pair{{p}, q}; }
int use_pair_b(int p) { return make_pair_b(p, p + 1).b; }
