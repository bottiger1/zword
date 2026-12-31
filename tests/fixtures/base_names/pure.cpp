// The runtime's routine in the slot of a pure function that two abstract
// classes have in their tables (their constructors are not inlined), and the
// base they have it from has no table. Built by build_msvc.sh. Never run.
extern "C" {
volatile int state;
__declspec(noinline) int probe(int a) { state += a; return state; }
}
struct Shape {
    int seen;
    virtual int area(int a) = 0;
    virtual int sides(int a) { return probe(a + seen) * 4; }
};
struct Flat : Shape {
    int flat;
    __declspec(noinline) Flat() { seen = 1; probe(2); flat = 3; }
};
struct Solid : Shape {
    int solid;
    __declspec(noinline) Solid() { seen = 4; probe(5); solid = 6; }
};
struct Square : Flat {
    int area(int a) override { return probe(a) * 2; }
};
struct Cube : Solid {
    int area(int a) override { return probe(a) * 3; }
};
extern "C" __declspec(dllexport) void *make(int kind) {
    if (kind) return new Square();
    return new Cube();
}
