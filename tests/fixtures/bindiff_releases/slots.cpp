// A library in two releases. LEVEL 2 adds a virtual function in the middle
// of a class, so that the slots behind it move, and changes some functions.
struct Shape {
    virtual int sides(int scale);
#if LEVEL == 2
    virtual int corners(int scale);
#endif
    virtual int area(int scale);
    virtual int color(int scale);
    virtual ~Shape();
    int kept;
};
struct Square : Shape {
    int area(int scale) override;
};
int Shape::sides(int scale) { return scale + kept; }
#if LEVEL == 2
int Shape::corners(int scale) { return scale * 5 + kept; }
#endif
int Shape::area(int scale) { return scale * 3; }
int Shape::color(int scale) { return scale ^ kept; }
Shape::~Shape() { kept = 0; }
int Square::area(int scale) { return scale * scale; }

struct Plain {
    virtual int first(int);
    virtual int second(int);
    virtual int third(int);
};

struct Node {
#if LEVEL == 2
    void *more;
#endif
    void *first;
    int (*call)(int);
};

extern "C" {
void say(const char *text);
Shape *new_shape() { return new Shape; }
Shape *new_square() { return new Square; }

// Only the slot moved. gcc compares the function of the first with
// Shape::area before it calls it; that of the others too.
int area_of(Shape *shape) { return shape->area(7) + 1; }
int color_of(Shape **shapes) { return shapes[2]->color(2) - 1; }
int area_and_color(Shape *shape) { return shape->area(1) + shape->color(2); }

// The slot moved, and the text is another.
int area_told(Shape *shape) {
    say(LEVEL == 2 ? "the area is new" : "the area is old");
    return shape->area(9);
}
// The slot moved, and the argument is another.
int area_scaled(Shape *shape) { return shape->area(LEVEL == 2 ? 11 : 12); }
// Another function is called: color in place of area.
int picked(Shape *shape) {
#if LEVEL == 2
    return shape->color(3) + 2;
#else
    return shape->area(3) + 2;
#endif
}
// Another function of a class whose slots did not move: the code differs as
// if they had.
int moved_by_hand(Plain *plain) {
    return LEVEL == 2 ? plain->third(5) + 4 : plain->second(5) + 4;
}
// No virtual call: the pointer lies in the structure.
int called_back(Node *node) { return node->call(4) + 3; }
// No call at all.
void *first_of(Node *node) { return node->first; }
}
