// The classes. PLAIN leaves out what C does not have: the layouts are the same.
struct Empty { };
#ifdef PLAIN
struct Id { int a; };
struct Pair { int a, b; };
struct Hidden { int a, b; };
struct Under : Pair { };
struct Dist : Empty { float v; };
struct Mixed { float f; int i; };
union Num { double d; float f[2]; int i[2]; };
struct Small { short s; };
struct Later { int a; };
struct Flag { bool set; };
#else
struct Id { int a; Id(int x) : a(x) { } };
struct Pair { int a, b; Pair() { } Pair(int x, int y) : a(x), b(y) { } };
class Hidden { int a, b; public: static Hidden of(int x) { Hidden h; h.a = x; h.b = x * 5; return h; } int sum() const { return a + b * 3; } };
struct Under : Pair { };
struct Dist : Empty { float v; };
struct Mixed { float f; int i; Mixed(float x, int y) : f(x), i(y) { } };
union Num { double d; float f[2]; int i[2]; Num() { } };
struct Small { short s; Small(int x) : s((short)x) { } };
struct Flag { bool set; Flag(bool x) : set(x) { } };
struct Later;
typedef Later (*Make)(int);
#endif
// Come back in RAX.
struct Plain { int a, b; };
struct Reals { float x, y; };
union Word { int i; float f; };
