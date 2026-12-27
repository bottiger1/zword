// Functions that end in calls through pointers. Built by build.sh.
#define EXPORT extern "C" __declspec(dllexport)

struct Item;
struct Registry {
    virtual int added(Item *item);
    virtual int changed(Item *item);
    virtual int check(Item *item);
};

// Each call is made for what it does. On the way over the second one the
// result of the first is lost.
EXPORT void announce(Registry *first, Registry *second, Item *item, Item *other) {
    first->added(item);
    if (other) first->added(other);
    if (second) second->changed(item);
}

// The same code but for the caller below, which reads the result.
EXPORT __declspec(noinline) int latest(Registry *first, Registry *second, Item *item, Item *other) {
    int result = first->changed(item);
    if (other) result = first->changed(other);
    if (second) result = second->added(item);
    return result;
}

EXPORT int uses_latest(Registry *first, Item *item, int *out) {
    *out = latest(first, first, item, item) + 1;
    return 3;
}

// The first error is the result.
EXPORT int check_all(Registry *first, Registry *second, Item *item, int which) {
    int error;
    if (which) {
        error = first->check(item);
    } else {
        error = second->added(item);
    }
    if (error != 0) return error;
    return second->changed(item);
}

// One call or the other, and nothing behind either.
EXPORT int one_of(Registry *first, Registry *second, Item *item) {
    return first ? first->check(item) : second->check(item);
}
