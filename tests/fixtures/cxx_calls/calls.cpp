// Exported C++ functions of a shared object, called from other exported
// functions of the same object. The calls stay interposable, so they go
// through PLT entries whose relocations bind symbols the object defines.
namespace zoo {

struct Animal {
    long legs;
    explicit Animal(long legs);
    ~Animal();
    long walk(long steps);
    long rest(int hours) const;
    static long count(int a, long b);
    Animal &operator=(const Animal &other);
};

struct Trio {
    long a, b, c;
};

Trio make_trio(long x);

}  // namespace zoo

long plain(int a, long *b);

template <typename T>
T pick(T a, T b);

#define KEEP __attribute__((noinline, used))

namespace zoo {

KEEP Animal::Animal(long legs) : legs(legs) {}
KEEP Animal::~Animal() { legs = -1; }
KEEP long Animal::walk(long steps) { return legs * steps; }
KEEP long Animal::rest(int hours) const { return legs + hours; }
KEEP long Animal::count(int a, long b) { return a + b; }
KEEP Animal &Animal::operator=(const Animal &other) {
    legs = other.legs + 1;
    return *this;
}
KEEP Trio make_trio(long x) { return Trio{x, x + 1, x + 2}; }

}  // namespace zoo

KEEP long plain(int a, long *b) { return a + *b; }

template <typename T>
KEEP T pick(T a, T b) {
    return a < b ? b : a;
}
template long pick<long>(long, long);

// Each caller hands its own arguments on, or sets them.
KEEP void drop(zoo::Animal *a) { a->~Animal(); }
KEEP long forward_walk(zoo::Animal *a, long steps) { return a->walk(steps); }
KEEP long forward_rest(const zoo::Animal *a, int hours) { return a->rest(hours); }
KEEP long counts(int a) { return zoo::Animal::count(a, 7) + zoo::Animal::count(a, 9); }
KEEP void assign(zoo::Animal *a, const zoo::Animal *b) { *a = *b; }
KEEP long trio_sum(long x) {
    zoo::Trio t = zoo::make_trio(x);
    return t.a + t.b + t.c;
}
KEEP long plains(int a) {
    long b = a * 3;
    return plain(a, &b) + plain(a + 1, &b);
}
KEEP long picks(long a) { return pick<long>(a, 5) + pick<long>(a, 6); }
KEEP void build(zoo::Animal *a, long legs) {
    zoo::Animal made(legs);
    *a = made;
}
