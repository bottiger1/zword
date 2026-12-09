// Classes whose methods read and write fields through `this`: each
// method touches some of the fields, so a class's layout is known only
// from all of its methods together. Single and multiple inheritance, a
// virtual base, float and pointer fields, and a field read at two widths.
// Freestanding: no C++ runtime is linked.
typedef decltype(sizeof(0)) zw_size;
static unsigned char zw_heap[1 << 12];
static zw_size zw_used;
void *operator new(zw_size n) {
    void *p = zw_heap + zw_used;
    zw_used += (n + 15) & ~(zw_size)15;
    return p;
}
void operator delete(void *) noexcept {}
void operator delete(void *, zw_size) noexcept {}
#if defined(_WIN32)
#define ZW_EXPORT __declspec(dllexport)
extern "C" void _pei386_runtime_relocator() {}
extern "C" int _purecall() { return 0; }
#else
#define ZW_EXPORT __attribute__((visibility("default")))
extern "C" void __cxa_pure_virtual() {}
#endif
#define ZW_NOINLINE __attribute__((noinline))

struct Node {
    Node *next;
    int value;
};

struct Shape {
    virtual ~Shape() {}
    virtual int area() = 0;
    virtual void grow(int by) { size += by; }
    virtual int count() { return size + (int)flags; }
    int size = 1;
    unsigned char flags = 2;
};

struct Circle : Shape {
    int area() override { return (int)(radius * radius * 3.0f) + size; }
    void grow(int by) override { radius += (float)by; size += 1; }
    float radius = 2.0f;
    double weight = 1.5;
};

struct Labelled {
    virtual int label() { return id * 2; }
    virtual void relabel(int to) { id = to; serial += 1; }
    int id = 7;
    long long serial = 0;
};

struct Box : Shape, Labelled {
    int area() override { return width * height; }
    int label() override { return id + width; }
    int count() override { return size + (int)wide; }
    void link(Node *n) { n->next = head; head = n; }
    ZW_NOINLINE virtual int sum() {
        int total = 0;
        for (Node *n = head; n; n = n->next) total += n->value;
        return total;
    }
    int width = 3;
    int height = 4;
    long long wide = 5;
    Node *head = nullptr;
};

struct Crate : Box {
    int area() override { return width * height * depth; }
    void grow(int by) override { depth += by; height += by; }
    int depth = 6;
};

// A virtual base: its fields are reached through the vbase offset.
struct Tagged {
    virtual int tag() { return mark; }
    int mark = 9;
};

struct Item : virtual Tagged {
    virtual int weigh() { return grams + 1; }
    int grams = 11;
};

ZW_NOINLINE int poke(Shape *shape, int n) { shape->grow(n); return shape->area() + shape->count(); }
ZW_NOINLINE int tag(Labelled *l, int n) { l->relabel(n); return l->label(); }

extern "C" ZW_EXPORT int entry(int k) {
    Circle *circle = new Circle;
    Box *box = new Box;
    Crate *crate = new Crate;
    Item *item = new Item;
    Node *node = new Node;
    node->value = k;
    box->link(node);
    return poke(circle, k) + poke(box, k) + poke(crate, k) + tag(box, k) + tag(crate, k)
        + box->sum() + item->weigh() + item->tag();
}
