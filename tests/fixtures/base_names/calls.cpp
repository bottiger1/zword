// Direct calls of functions that several classes have from one base. Built by
// build.sh as names.cpp is. Never run.
extern "C" void take(void *);
extern "C" int probe(int);

// No vtable in the image: the constructor is inlined.
struct Shape {
    int seen;
    virtual int area() = 0;
    __attribute__((noinline)) virtual int sides() { return probe(seen) + 4; }
};
struct Square : Shape {
    int area() override { return probe(seen) * 2; }
};
struct Round : Shape {
    int area() override { return probe(seen) * 3; }
};

// Has objects of its own, and so a vtable.
struct Pet {
    int seen;
    virtual int noise() { return probe(seen) * 5; }
    __attribute__((noinline)) virtual int legs() { return probe(seen) + 6; }
};
struct Dog : Pet {
    int noise() override { return probe(seen) * 7; }
};
struct Cat : Pet {
    int noise() override { return probe(seen) * 11; }
};

template <class T> static void make() {
    T made;
    take(&made);
}
extern "C" __attribute__((visibility("default"))) void entry() {
    make<Square>();
    make<Round>();
    make<Pet>();
    make<Dog>();
    make<Cat>();
}
extern "C" __attribute__((visibility("default"))) int count(Shape *shape, Pet *pet) {
    return shape->Shape::sides() * 13 + pet->Pet::legs();
}
