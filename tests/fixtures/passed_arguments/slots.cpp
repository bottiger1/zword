// Virtual calls that pass what another statement needed in the same register.
// Build with ./build.sh msvc.
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;

struct Item { int kind; Item *next; };
struct Registry {
    virtual int count() = 0;
    virtual int holds(Item *item) = 0;
    virtual int weigh(float weight) = 0;
    virtual int kind_of(int kind) = 0;
    virtual int step(Item *item, int by) = 0;
};
struct Left { virtual int left() = 0; int a; };
struct Right { virtual int right() = 0; virtual int put(Item *item) = 0; int b; };
struct Both : Left, Right { virtual int own(Item *item) = 0; };
struct Holder { Item *item; Registry *registry; Both *both; float weight; };

EXPORT int hold(Holder *h) { Item *i = h->item; return i ? h->registry->holds(i) + 1 : 0; }
EXPORT int hold_received(Holder *h, Item *i) { return i ? h->registry->holds(i) + 1 : 0; }
EXPORT int weigh(Holder *h) { float w = h->weight; return w > 1.0f ? h->registry->weigh(w) + 1 : 0; }
EXPORT int kind_of(Holder *h, int k) { return k > 3 ? h->registry->kind_of(k) + 1 : 0; }
EXPORT int second_base(Holder *h) { Item *i = h->item; return i ? h->both->put(i) + 1 : 0; }
EXPORT int own_slot(Holder *h) { Item *i = h->item; return i ? h->both->own(i) + 1 : 0; }
// What is in the register is no argument.
EXPORT int count(Holder *h) { Item *i = h->item; return i ? h->registry->count() + 1 : 0; }
EXPORT int right(Holder *h) { Item *i = h->item; return i ? h->both->right() + 1 : 0; }
EXPORT int step(Holder *h, int by) { Item *i = h->item; return i && by ? h->registry->step(i, by) + 1 : 0; }
