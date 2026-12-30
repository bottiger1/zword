// Local variables whose type the calls alone do not say, or say wrongly. The
// ones of `unoptimized` are on the stack, the others in registers.

#define SHOWN extern "C" __declspec(dllexport)
#define CALLED extern "C" __declspec(noinline)

struct Shape {
    int sides;
    int color;
};
struct Square : Shape {
    int width;
    int height;
};
// As large as a Shape.
struct Point {
    int x;
    int y;
};
enum Fill { EMPTY, STRIPED, SOLID = 7 };

volatile int total;
void *volatile kept;
char *bytes;
unsigned long long limit;

CALLED void sink(int value) { total += value; }
CALLED void keep(void *value) { kept = value; }
CALLED void *make(int count) { total += count; return bytes + count; }
CALLED Shape *find(int count) { total -= count; return (Shape *)(bytes + count * 2); }
CALLED int next(int count) { total ^= count; return total; }
CALLED bool drawn(const Shape *shape) { return shape->color == total; }
CALLED void paint(Fill fill) { total = fill; }
CALLED void paint_shape(Shape *shape) { shape->color = total; }
CALLED bool both(Shape *shape, Point *point) { return shape ? shape->sides : point ? point->x : total; }

// A `void *` by its call and by both that take it.
SHOWN int made(int count) {
    Shape *shape = (Shape *)make(count);
    keep(shape);
    sink(count);
    keep(shape);
    return count;
}

// A `Shape *` by its call, a Square of the source.
SHOWN int found(int count) {
    Square *square = (Square *)find(count);
    sink(count);
    keep(square);
    return square->height + square->sides;
}

// Taken as a Shape, which a Point is as large as.
SHOWN int taken(int count) {
    Point *point = (Point *)make(count);
    if (drawn((Shape *)point) && drawn((Shape *)point))
        sink(count);
    return count;
}

// A number by its call.
SHOWN int filled(int count) {
    Fill fill = (Fill)next(count);
    sink(count);
    paint(fill);
    if (fill < STRIPED)
        sink(fill);
    return count;
}

// A number of the source, though a call takes it as a Shape.
SHOWN long long numbered(int count) {
    long long number = (long long)make(count);
    sink(count);
    keep((void *)number);
    return number + count;
}

struct Crate {
    long long weights[6];
};

// The loop is a part of its own, whose unwind record goes on from the
// function's: a Crate, which `drawn` takes as a Shape.
SHOWN int parted(int count) {
    for (int at = 0; at < count; at++) {
        Crate *crate = (Crate *)make(at);
        if (crate && drawn((Shape *)crate))
            paint_shape((Shape *)crate);
    }
    return total;
}

// `box` begins where the call before it has left its result, as `shape` did.
SHOWN int second(int count) {
    int sum = 0;
    Shape *shape = (Shape *)make(count);
    if (both(shape, (Point *)shape))
        sum += 84;
    Crate *box = (Crate *)make(count + 3);
    if (!box)
        return sum;
    if (drawn((Shape *)box))
        return sum + 18;
    return sum + total;
}

// A cast takes the `const` of the local away, and the store is through it.
SHOWN int looked(int count) {
    const Shape *seen = (const Shape *)make(count);
    keep((void *)seen);
    sink(count);
    ((Shape *)seen)->color = 3;
    return count;
}

// A pointer kept as a number.
SHOWN int counted(int count) {
    Shape *shape = (Shape *)make(count);
    keep(shape);
    sink(count);
    limit = (unsigned long long)shape;
    return count;
}

#pragma optimize("", off)
SHOWN int unoptimized(int count) {
    unsigned long long handle = count * 8ull + limit;
    if (drawn((Shape *)handle))
        return 2;
    paint_shape((Shape *)handle);
    return 3;
}
