// Here the class of the same name has a destructor and comes back in
// memory, its address in RDI. Synthetic names only.
#define NI __attribute__((noinline, visibility("default")))
struct Twin {
    int a, b;
    ~Twin();
};
Twin::~Twin() { a = 0; }
int seen_first, seen_second;
NI Twin make_twin_b(int p, int q) {
    seen_first = p;
    seen_second = q;
    return Twin{p, q};
}
