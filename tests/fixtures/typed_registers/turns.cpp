#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
struct Item { int amount; int kind; Item *next; float share; };
int volatile sink;
EXPORT int count(int kind) { sink = kind; return sink + 1; }
EXPORT void show(int value) { sink = value; }
EXPORT void give(Item *item) { sink = item->kind; }
// `size` steps twice and keeps its number; the register then holds `total`.
EXPORT int after(Item *items, int kind) {
    int size = count(kind);
    show(size);
    size += 3;
    show(size);
    show(kind);
    int total = count(5);
    show(total);
    show(kind);
    return total * kind;
}
// The other way round.
EXPORT int ahead(Item *items, int kind) {
    int total = count(5);
    show(total);
    show(kind);
    show(total);
    int size = count(kind);
    show(size);
    size += 3;
    show(size);
    show(kind);
    return size * kind;
}
// In two ways of one `if`.
EXPORT int either(Item *items, int kind) {
    int left = count(kind);
    show(left);
    show(left + kind);
    if (kind > 7) {
        Item *last = items->next;
        give(last);
        last += kind & 3;
        give(last);
        show(kind);
        last->amount = kind;
        return 1;
    }
    int right = count(9);
    show(right);
    give(items);
    return right;
}
