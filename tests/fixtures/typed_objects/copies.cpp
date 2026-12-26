// copies.cpp: variables that hold one another's value. In the first functions
// a register is copied only to keep one variable, in the others the older
// value is read after the newer one was made.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
extern "C" long _InterlockedCompareExchange(long volatile *, long, long);
#pragma intrinsic(_InterlockedCompareExchange)
#define SWAPPED(at, now, was) (int)_InterlockedCompareExchange((long volatile *)(at), (now), (was))
#else
#define NI __attribute__((noinline))
#define EX extern "C" __attribute__((visibility("default")))
#define SWAPPED(at, now, was) __sync_val_compare_and_swap((at), (was), (now))
#endif

struct Link {
    int value;
    unsigned weight;
    Link *next;
};

int total = 5;

NI int follow(Link *link, int value) {
    link->value += value;
    return total += link->weight;
}

// One variable.
EX int walked(Link *link, int stop) {
    int value = link->value;
    while (value != stop) value = follow(link, value);
    link->weight = value;
    return value;
}

EX int chosen(Link *link, int kind) {
    int value = link->value;
    if (kind > 3) value = follow(link, kind);
    link->weight = value + 1;
    return value;
}

EX int summed(Link *link) {
    int sum = 0;
    for (Link *at = link; at; at = at->next) sum += follow(at, sum);
    return sum;
}

// Two.
EX unsigned divisor(Link *link) {
    unsigned a = link->value, b = link->weight;
    while (b) {
        unsigned rest = a % b;
        a = b;
        b = rest;
    }
    return a;
}

EX void ordered(Link *link, int kind) {
    int low = link->value, high = link->next->value;
    if (low > high) {
        int kept = low;
        low = high;
        high = kept;
    }
    follow(link, low);
    link->value = low;
    link->next->value = high;
}

EX int before_last(Link *link) {
    Link *last = link, *before = link;
    while (last->next) {
        before = last;
        last = last->next;
    }
    return before->value - last->value;
}

EX int changed(Link *link, int kind) {
    int value = link->value;
    int old = value;
    if (kind & 1) value = follow(link, kind);
    follow(link, old);
    return value - old;
}

EX int counted(Link *link, int more) {
    int old = link->value, found;
    while ((found = SWAPPED(&link->value, old + more, old)) != old) old = found;
    return old * 3 + more;
}

EX int mixed(Link *link, int kind) {
    int value = link->value;
    unsigned size = value;
    if (kind & 1) size = follow(link, kind);
    return size > 5 ? value / 3 : (int)(size / 3);
}
