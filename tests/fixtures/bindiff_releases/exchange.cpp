// A library in two releases. LEVEL 2 adds a virtual function in front of
// area, so that its slot moves in every function here. Those in CHANGED have
// a change of their own beside it: what goes where in one call.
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

#if LEVEL > 1
#define CHANGED(old, later) later
#else
#define CHANGED(old, later) old
#endif

extern "C" {
void show(const char *);
void both(const void *, const void *);
void fill(void *);
}
static char buffer[64];
static int counter;
static thread_local int depth[4] __attribute__((tls_model("local-exec")));
extern "C" void start() { fill(buffer), fill(&counter); }

extern "C" void only_slot(Shape *shape, int k) {
    shape->area(k);
    both(buffer, "same");
    show("done");
}
extern "C" void other_way(Shape *shape, int k) {
    shape->area(k);
    show(k > 5 ? CHANGED("none", buffer) : CHANGED(buffer, "none"));
}
extern "C" void swapped(Shape *shape) {
    shape->area(1);
    both(CHANGED("text", buffer), CHANGED(buffer, "text"));
}
extern "C" void swapped_data(Shape *shape) {
    shape->area(2);
    both(CHANGED(buffer, &counter), CHANGED(&counter, buffer));
}
extern "C" void swapped_function(Shape *shape) {
    shape->area(3);
    both(CHANGED("text", (void *)start), CHANGED((void *)start, "text"));
}
