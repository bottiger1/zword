// The classes. C has them too, without the constructors: the layouts are the same.
struct Vec { float x, y, z; };
struct Odd { char c[3]; };
struct Six { short s[3]; };
struct Big { int a; double d; long long n[3]; };
struct Pair { int a, b; };
#ifdef PLAIN
struct Made { int a, b, c; };
struct Copied { int a, b; };
#else
struct Made { int a, b, c; Made(int x) : a(x), b(x + 1), c(x * 2) { } Made(const Made &m) : a(m.a), b(m.b), c(m.c + 1) { } };
struct Copied { int a, b; Copied(int x) : a(x), b(x + 1) { } Copied(const Copied &m) : a(m.a), b(m.b + 1) { } };
#endif
