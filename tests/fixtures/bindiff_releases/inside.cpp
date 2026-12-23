// A library in two releases. LEVEL 2 adds a virtual function in front of
// area, so that its slot moves in every function here, and one of the names
// is another.
struct Shape {
    Shape();
    virtual int sides();
#if LEVEL > 1
    virtual int corners(int);
#endif
    virtual int area(int);
    int size;
};
Shape::Shape() : size(0) {}
int Shape::sides() { return size; }
#if LEVEL > 1
int Shape::corners(int x) { return size ^ x; }
#endif
int Shape::area(int x) { return size * x; }

extern "C" void show(const void *);
#define HIDDEN __attribute__((visibility("hidden")))
extern "C" {
HIDDEN extern const long before[4];
HIDDEN extern const long names[4];
// g++ emits the last one first.
const long names[4] = {5, 6, 7, LEVEL};
const long before[4] = {1, 2, 3, 4};
}

// names is counted from one: the address lies in the object in front of it.
extern "C" void from_one(Shape *shape) {
    shape->area(1);
    show((const char *)names - 8);
}
// The address of the table is that of the class's own.
struct Box {
    Box(Shape *shape);
    virtual int open();
    int left;
};
Box::Box(Shape *shape) : left(0) { shape->area(2); }
int Box::open() { return left; }
