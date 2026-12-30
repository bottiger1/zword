// Copies of enum members of objects on the stack.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif

enum Color { RED, GREEN, BLUE = 40 };
enum Shape { ROUND, SQUARE = 40 };
enum Small : unsigned char { NONE, SOME };
struct Item {
    int id;
    Color color;
    Shape shape;
    Small small;
    int count;
};
union Either { Color color; int number; };
struct Mixed { int id; Either either; int count; };

volatile int g_calls;

NI void use(Item &item) {
    g_calls = g_calls + item.id + item.color + item.shape + item.small + item.count;
    item.id = 0;
}
NI void look(Mixed &mixed) {
    g_calls = g_calls + mixed.id + mixed.either.number + mixed.count;
    mixed.id = 0;
}

EX void from_member(const Item *from) {
    Item item;
    item.id = 1; item.color = from->color; item.shape = ROUND; item.small = NONE; item.count = 5;
    use(item);
}
EX void from_parameter(Color color) {
    Item item;
    item.id = 2; item.color = color; item.shape = ROUND; item.small = NONE; item.count = 5;
    use(item);
}
EX void from_object(const Item *from) {
    Item one, two;
    one.id = 3; one.color = from->color; one.shape = SQUARE; one.small = NONE; one.count = 5;
    use(one);
    two.id = 4; two.color = one.color; two.shape = ROUND; two.small = SOME; two.count = 6;
    use(two);
}
// Of another type: no assignment C++ takes.
EX void from_another(const Item *from) {
    Item item;
    item.id = 5; item.color = (Color)from->shape; item.shape = ROUND; item.small = NONE; item.count = 5;
    use(item);
}
EX void from_number(const Item *from) {
    Item item;
    item.id = 6; item.color = (Color)from->count; item.shape = ROUND; item.small = NONE; item.count = 5;
    use(item);
}
EX void to_union(const Item *from) {
    Mixed mixed;
    mixed.id = 7; mixed.either.color = from->color; mixed.count = 5;
    look(mixed);
}
