// Small class results under the Itanium C++ ABI: an 8-byte class with a
// non-trivial destructor is returned in memory, its address in RDI; an
// 8-byte trivial one in RAX. Synthetic names only.
#define NI __attribute__((noinline, visibility("default")))
struct Held {
    long value;
    NI ~Held();
};
struct Plain {
    int a, b;
};
Held::~Held() { value = 0; }
long seen_first, seen_second;
struct __attribute__((visibility("default"))) Keeper {
    long base;
    NI Held held(int k, int m);
    NI Plain plain(int k, int m);
};
Held Keeper::held(int k, int m) {
    Held h;
    h.value = k * base + m;
    seen_first = k;
    seen_second = m;
    return h;
}
Plain Keeper::plain(int k, int m) {
    Plain p;
    p.a = k * (int)base;
    p.b = m;
    seen_first = k;
    seen_second = m;
    return p;
}
NI Held make_held(int a, int b) {
    seen_first = a;
    seen_second = b;
    Held h;
    h.value = a + b;
    return h;
}
NI Plain make_plain(int a, int b) {
    seen_first = a;
    seen_second = b;
    Plain p;
    p.a = a;
    p.b = b;
    return p;
}
