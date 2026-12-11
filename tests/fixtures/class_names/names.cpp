// Class templates whose RTTI names and debug information names spell the
// same arguments differently (an unsigned literal `64u` in the demangled
// name, `64` in the debug information), a template of the same name over
// another argument type, two instances the debug information names alike,
// and classes for loaded types that do not fit them.
#define ZW_EXPORT __attribute__((visibility("default")))
#define ZW_NOINLINE __attribute__((noinline))

template <typename T, unsigned N> struct Ring {
    virtual ~Ring() {}
    virtual T at(unsigned i);
    T items[N];
    unsigned head = 0;
};
template <typename T, unsigned N> T Ring<T, N>::at(unsigned i) { return items[(head + i) % N]; }

template <typename T, int N> struct Box {
    virtual ~Box() {}
    virtual T get();
    T value[N];
};
template <typename T, int N> T Box<T, N>::get() { return value[N - 1]; }

template struct Ring<unsigned, 64u>;
template struct Ring<long, 8u>;
template struct Box<int, 4>;

// The debug information names both instances `Pick<64>`; the unsigned one
// comes first. Pick<64>: x at 0x10; Pick<64u>: x at 0x20.
template <auto N> struct Pick {
    virtual ~Pick() {}
    virtual long g() { return (long)x * N; }
    char pad[(decltype(N))-1 < 0 ? 8 : 24] = {};
    long x = N;
};
template struct Pick<64u>;
template struct Pick<64>;

// Accesses at 0x8 to 0x20, 8 bytes each.
struct Wide {
    virtual ~Wide() {}
    virtual long sum() { return a + b + c + e; }
    long a = 1, b = 2, c = 3, e = 4;
};
struct Kid : Wide {
    virtual long sum() override { return z + e; }
    long z = 7;
};
// 8 bytes at 0x8 and 0x10, 2 at 0xa, 1 at 0xf.
struct Over {
    virtual ~Over() {}
    virtual int mid() { return s[1] + c[7] + tail; }
    virtual long both() { return v + tail; }
    union {
        long v;
        short s[4];
        unsigned char c[8];
    };
    long tail = 9;
};

ZW_NOINLINE unsigned spin(Ring<unsigned, 64u> *ring) { return ring->at(3); }
ZW_NOINLINE long spin8(Ring<long, 8u> *ring) { return ring->at(1); }
ZW_NOINLINE int open(Box<int, 4> *box) { return box->get(); }

static Pick<64u> pick_unsigned;
static Pick<64> pick_int;
static Wide wide;
static Kid kid;
static Over over;

extern "C" ZW_EXPORT long entry(void *a, void *b, void *c, int i) {
    Wide *w = i ? &wide : &kid;
    return (long)spin((Ring<unsigned, 64u> *)a) + spin8((Ring<long, 8u> *)b)
        + open((Box<int, 4> *)c) + pick_unsigned.g() + pick_int.g() + w->sum() + over.mid()
        + over.both();
}
