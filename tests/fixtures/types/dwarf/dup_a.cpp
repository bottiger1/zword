// Two units define a class of one name differently: here it is trivial
// and comes back in RAX. Synthetic names only.
#define NI __attribute__((noinline, visibility("default")))
struct Twin {
    int a, b;
};
extern int seen_first, seen_second;
NI Twin make_twin_a(int p, int q) {
    seen_first = p;
    seen_second = q;
    return Twin{p, q};
}
