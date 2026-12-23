// A static table in instances of one function template: records of 16 bytes
// in those of Short, of 32 bytes in that of Long.
extern "C" void one(const char *, long);
template <class T> void each() {
    static T rows[12] = {T::make(1), T::make(2),  T::make(3),  T::make(4),
                         T::make(5), T::make(6),  T::make(7),  T::make(8),
                         T::make(9), T::make(10), T::make(11), T::make(12)};
    for (int i = 0; i < 12; i++)
        one(rows[i].name, rows[i].number);
}
template <int N> struct Short {
    const char *name;
    long number;
    static constexpr Short make(long i) { return {"short", i + N}; }
};
struct Long {
    const char *name;
    long number;
    long zero;
    long more;
    static constexpr Long make(long i) { return {"long", i, 0, i + 40}; }
};
extern "C" void run() {
    each<Short<1>>();
    each<Short<2>>();
    each<Short<3>>();
    each<Short<4>>();
    each<Long>();
}
