// Functions that several classes have from one base. Built by build.sh with
// GCC and stripped: the names in the test are those of this source. Never run.
extern "C" void take(void *);
extern "C" int probe(int);

// Its constructor is inlined into those of the classes below, which write
// their own vtables: the image has none of Shape's.
struct Shape {
    int seen;
    virtual int area() = 0;
    virtual int sides() { return probe(seen) + 4; }
};
struct Square : Shape {
    int area() override { return probe(seen) * 2; }
};
struct Round : Shape {
    int area() override { return probe(seen) * 3; }
};

// As Shape, and one class between, without a vtable either, has a function of
// its own in the slot.
struct Tool {
    int seen;
    virtual int use() = 0;
    virtual int cost() { return probe(seen) + 5; }
};
struct Saw : Tool {
    int use() override { return probe(seen) * 5; }
};
struct File : Tool {
    int use() override { return probe(seen) * 7; }
};
struct Cheap : Tool {
    int cost() override { return probe(seen) + 6; }
};
struct Nail : Cheap {
    int use() override { return probe(seen) * 11; }
};
struct Bolt : Cheap {
    int use() override { return probe(seen) * 13; }
};

template <class T> static void make() {
    T made;
    take(&made);
}
extern "C" __attribute__((visibility("default"))) void entry() {
    make<Square>();
    make<Round>();
    make<Saw>();
    make<File>();
    make<Nail>();
    make<Bolt>();
}
