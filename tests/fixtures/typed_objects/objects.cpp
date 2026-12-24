// Objects with virtual functions: their tables, the objects `new` and
// `dynamic_cast` give, a result returned in memory, and members of a global
// structure. Nothing here is ever run.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
typedef unsigned long long size;
class type_info {
public:
    virtual ~type_info();
};
type_info::~type_info() {}
extern "C" NOINLINE void *__RTDynamicCast(void *object, long, void *from, void *to, int) {
    return from == to ? object : 0;
}
extern "C" NOINLINE int _purecall() { return 0; }
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
typedef unsigned long size;
#endif

volatile int sink;
char arena[4096];

NOINLINE void *operator new(size bytes) { return arena + bytes * sink; }
NOINLINE void operator delete(void *object, size bytes) { sink = (int)bytes; }
NOINLINE void operator delete(void *object) { sink = 1; }

struct Shape {
    int id;
    Shape(int number) : id(number) {}
    virtual ~Shape();
    virtual int area();
    virtual int edges(int skip);
};
struct Named {
    int length;
    virtual int label(int at);
    virtual int rename(int to);
};
struct Square : Shape, Named {
    int side;
    int depth;
    Square(int number, int width) : Shape(number), side(width), depth(0) { length = width; }
    int area();
    int label(int at);
};
struct Cell {
    int width;
    int height;
    Shape *shape;
};
struct Board {
    int count;
    Square *first;
    Cell *cells;
    Named badge;
};
struct Report {
    int sum;
    int most;
    Shape *worst;
};

Board board;

NOINLINE Shape::~Shape() { sink = id; }
NOINLINE int Shape::area() { return sink; }
NOINLINE int Shape::edges(int skip) { return sink - skip; }
NOINLINE int Named::label(int at) { return sink + at; }
NOINLINE int Named::rename(int to) { return sink * to; }
NOINLINE int Square::area() { return side * side; }
NOINLINE int Square::label(int at) { return side + at; }
NOINLINE Report survey(Shape *shape) {
    Report report = {sink, shape->id, shape};
    return report;
}

// A pointer that is a member of a global structure.
EXPORT int first_side() { return board.first->side; }
// An element behind one, with the product in its own variable.
EXPORT int cell_height(int row) {
    Cell *cell = &board.cells[row];
    sink = cell->width;
    return cell->height;
}
// `new` with the constructors in place: two tables.
EXPORT int make(int width) {
    Square *square = new Square(sink, width);
    square->depth = sink;
    return square->side;
}
// Through the first and the second table, and that of a member.
EXPORT int calls(Square *square, int at) { return square->edges(at) + square->rename(at); }
EXPORT int badge_label(Board *of, Board *to) {
    Named *badge = &to->badge;
    return of->count + badge->label(3);
}
// The entry of the destructor.
EXPORT int drop(Shape *shape) {
    sink = shape->id;
    delete shape;
    return sink;
}
EXPORT int side_of(Shape *shape) {
    Square *square = dynamic_cast<Square *>(shape);
    return square ? square->side : 0;
}
EXPORT int worst_of(Shape *shape) {
    const Report &report = survey(shape);
    return report.sum + report.worst->id;
}
