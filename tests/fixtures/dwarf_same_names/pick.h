// GCC's debug information names Pick<64> (an int argument) and Pick<64u>
// (unsigned) both `Pick<64>`; their layouts differ (x at 0x10 and 0x20).
template <auto N> struct Pick {
    virtual ~Pick() {}
    virtual long g();
    char pad[(decltype(N))-1 < 0 ? 8 : 24] = {};
    long x = N;
};
template <auto N> long Pick<N>::g() { return (long)x * N; }

struct Solo {
    long a;
    long b;
};
