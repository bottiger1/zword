/* Types travelling between functions: a type applied to one function's
   parameter reaches its callers' variables, the functions whose results
   they keep, the parameters every caller passes it in, and the variables
   a function loads through a typed pointer. Internal functions are static
   and never inlined, so the image enters them only through direct calls. */
#include <stdlib.h>

struct Dog {
    int legs;
    int age;
    struct Dog *next;
    long weight;
};

#define INTERNAL static __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))

INTERNAL struct Dog *make_dog(int age)
{
    struct Dog *d = calloc(1, sizeof *d);
    if (d) {
        d->legs = 4;
        d->age = age;
    }
    return d;
}

INTERNAL void feed(struct Dog *d)
{
    d->weight += d->age;
    if (d->next)
        d->next->legs = 3;
}

INTERNAL void pet(struct Dog *d, int times)
{
    d->age += times;
    d->legs = 4;
}

INTERNAL void feed_all(struct Dog **list, int n)
{
    for (int i = 0; i < n; i++) {
        struct Dog *d = list[i];
        feed(d);
        d->age += 1;
    }
}

INTERNAL int adopt(int age)
{
    struct Dog *d = make_dog(age);
    if (!d)
        return 0;
    feed(d);
    pet(d, 2);
    return d->legs;
}

INTERNAL long walk(struct Dog *d)
{
    long total = 0;
    struct Dog *n = d->next;
    while (n) {
        total += n->weight;
        n = n->next;
    }
    return total + d->age;
}

INTERNAL void groom(struct Dog *d, int times)
{
    for (int i = 0; i < times; i++)
        feed(d);
    pet(d, times);
}

EXPORT long run(struct Dog **list, int n, int age)
{
    feed_all(list, n);
    groom(list[0], n);
    return adopt(age) + walk(list[1]);
}
