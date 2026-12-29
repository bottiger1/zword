// Objects of the frame handed to operators and instances of templates, whose
// parameters have the types the names say. Nothing here is ever run.
// Built like carry.cpp (build.sh).
#if defined(_MSC_VER)
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline, noclone))
#endif

struct Spot { int x, y; };
struct Seen : Spot { int count; long long at; };

template <class T> NOINLINE void fill(T *from, T *to, int first) {
    for (; from != to; ++from) *from = first++;
}
template <class T> NOINLINE int rated(const T *from, const T *to) {
    int rate = 1;
    for (; from != to; ++from) rate = rate * 3 + *from;
    return rate;
}
template <class T> NOINLINE int weighed(const T *one, int by) { return one->x * by + one->y; }
template <class T> NOINLINE int hashed(const void *data, int size) {
    int hash = 7;
    for (int i = 0; i < size; ++i) hash = hash * 31 + ((const T *)data)[i];
    return hash;
}
NOINLINE int operator%(const Spot &one, const Seen *other) {
    return one.x * other->y + one.y * other->count;
}

// The end of `line` is no `int` of it.
EXPORT int ranged(int first) {
    int line[4];
    fill(line, line + 4, first);
    return rated(line, line + 4);
}
// The same type, one it begins with, and no type at all.
EXPORT int taken(int first) {
    Seen seen;
    seen.x = first;
    seen.y = first + 1;
    seen.count = first + 2;
    seen.at = first * 5LL;
    int sum = weighed<Seen>(&seen, first);
    sum += weighed<Spot>(&seen, sum);
    return sum + hashed<unsigned char>(&seen, sum & 7);
}
EXPORT int crossed(int first) {
    Seen seen;
    seen.x = first;
    seen.y = first + 1;
    seen.count = first + 2;
    seen.at = first * 5LL;
    return seen % &seen;
}
