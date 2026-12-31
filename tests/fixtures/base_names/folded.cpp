// A direct call of an override whose code is that of another class's. Built by
// build.sh and build_msvc.sh. Never run.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif
extern "C" {
volatile int state;
NOINLINE int probe(int a) { state += a; return state; }
}
struct Shape {
    int seen;
    virtual int area(int) = 0;
};
struct Square : Shape {
    NOINLINE int area(int a) override;
};
struct Round : Shape {
    NOINLINE int area(int a) override;
};
int Square::area(int a) { return probe(a + seen) * 2; }
int Round::area(int a) { return probe(a + seen) * 2; }
EXPORT void *make(int kind) {
    if (kind) return new Square();
    return new Round();
}
EXPORT int measure(Square *square) { return square->Square::area(3) + 1; }
