// Parameters that are references although their declarations need not show it:
// DWARF keeps the typedef, `Box<float>::reference v1`. Each function stores
// through one last, and nothing in it reads what it stores. The names are
// those the readable text gives its own values. Built by build.sh.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
extern "C" int _fltused = 1;
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif

template <class T> struct Box {
    typedef T &reference;
    typedef T &&moved;
    T a[4];
};
template <class A, class B> struct Two {
    typedef A first;
    typedef B second;
};
template <class T> struct Id {
    using type = T;
};
typedef int &Number;
typedef Number Again;
enum Kind { none, some, all };
typedef Kind &Kinds;

EXPORT void element(Box<float> *b, Box<float>::reference v1, float q) {
    b->a[0] = v1;
    v1 = q * b->a[1];
}

EXPORT void through_two(const int *p, Again v1, const Number v2) {
    v1 = p[0] + 7;
    v2 = p[1] ^ p[2];
}

EXPORT void moved_from(const int *p, Box<int>::moved v1) { v1 = p[0] * 3; }

EXPORT void alias(const int *p, Id<int &>::type v1) { v1 = p[0] ^ p[1]; }

EXPORT void of_an_enum(int c, Kinds v1) { v1 = c > 3 ? some : all; }

EXPORT void repeated(Id<float &>::type v1, float q, int n) {
    for (int i = 0; i < n; i++)
        q = q * v1 + 1.0f;
    v1 = q;
}

// The type is a value, though a reference is in its name: what the function
// gives it is lost at the return.
EXPORT int a_value(const int *p, Two<int &, int>::second v1) {
    int t = v1 * p[0];
    v1 = p[1];
    return t;
}
