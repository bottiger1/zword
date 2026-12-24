// The type descriptors a `dynamic_cast` passes to the run-time library.
#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define X extern "C" __attribute__((visibility("default"), noinline))
#endif
struct Shape {
    int sides;
    Shape(int n) : sides(n) {}
    virtual ~Shape() {}
    virtual int area() { return sides; }
};
struct Square : Shape {
    int edge;
    Square(int e) : Shape(4), edge(e) {}
    int area() override { return edge * edge; }
};
X Shape *new_shape(int n) { return new Shape(n); }
X Shape *new_square(int e) { return new Square(e); }
X int edge_of(Shape *shape) {
    Square *square = dynamic_cast<Square *>(shape);
    return square ? square->edge : -1;
}
