// Two units each define a class `Pair` in an anonymous namespace. Here it
// is trivial and comes back in RAX. Synthetic names only.
#define NI __attribute__((noinline, visibility("default")))
namespace { struct Pair { int a; int b; }; }
int seen_first, seen_second;
NI Pair make_pair_a(int p, int q) { seen_first = p; seen_second = q; return Pair{p, q}; }
int use_pair_a(int p) { return make_pair_a(p, p + 1).b; }
