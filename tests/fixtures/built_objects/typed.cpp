// Virtual calls on parameters whose class the function's symbol tells, once
// it is known which register each declared parameter arrives in.
#define EXPORT __attribute__((visibility("default"), noipa))

int calls;

struct Shape {
    virtual int area() { return 3; }
    virtual int sides() { return 4; }
};
struct Solid : Shape {
    virtual int volume() { return 5; }
};
struct Tool {
    virtual int use() { return 6; }
    virtual int wear() { return 7; }
};
struct Answer {
    long low, high, sum;
};

struct Owner {
    virtual int id() { return 8; }
    Answer ask(Tool *tool, Shape *shape) const;
    int measure(Shape *shape) const;
    void count(Shape *shape) const;
};

// The result is returned in memory: its address comes before `this`.
EXPORT Answer Owner::ask(Tool *tool, Shape *) const {
    return {tool->use(), calls, 1};
}
EXPORT int Owner::measure(Shape *shape) const { return shape->sides() + 1; }
EXPORT void Owner::count(Shape *shape) const { calls += shape->sides(); }

// A floating-point parameter takes no integer register.
EXPORT int scaled(float by, Shape *shape, Tool *tool) {
    calls += (int)by;
    return shape->sides() * 2 + tool->wear();
}
// The object is of a class derived from the declared one.
EXPORT int hollow(Shape *shape) { return static_cast<Solid *>(shape)->volume() + 1; }

// A member of a class without a virtual function takes `this` as well, and
// the symbol does not say whether it is a member or a namespace's function.
struct Kit {
    long n;
    int both(Shape *shape, Tool *tool);
};
EXPORT int Kit::both(Shape *shape, Tool *tool) {
    n += tool->use();
    return shape->sides() * 2;
}
// It never returns its result, so nothing shows whether it has one in memory.
EXPORT Answer endless(Tool *tool, Shape *) {
    int by = tool->wear();
    for (;;) calls += by;
}

Shape shape;
Solid solid;
Tool tool;
Owner owner;
