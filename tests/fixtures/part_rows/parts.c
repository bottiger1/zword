/* Functions the compiler describes with several unwind rows, or splits into a
   hot and a cold part. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#define COLD __declspec(noinline)
#else
#define EXPORT __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#define COLD __attribute__((noinline, cold))
#endif

typedef unsigned long long word;

EXPORT int log_count;
EXPORT const char *log_text;

EXPORT COLD void complain(const char *text, int code)
{
    log_text = text;
    log_count += code;
}

EXPORT NOINLINE int step(int *slot, int by)
{
    *slot += by;
    return *slot ^ log_count;
}

struct list {
    int size;
    int limit;
    int *items;
    int total;
};

/* What follows the early return needs more saved registers than what is before
   it. */
EXPORT int walk(struct list *list, int by)
{
    int first = step(&list->size, by);
    int sum = 0, last = 0, i;
    if (first <= by)
        return first;
    for (i = 0; i < list->limit; i++) {
        last = step(&list->items[i], by + sum);
        sum += last * list->limit;
        if (sum > list->limit)
            complain("over the limit", sum);
    }
    list->total = sum;
    return sum + last;
}

/* The error path is cold and goes on in the function. */
EXPORT int reserve(struct list *list, int more)
{
    int before = list->size;
    int after = step(&list->size, more);
    if (after > list->limit) {
        complain("no room left", after);
        complain("in reserve", before);
        list->size = before;
        return -1;
    }
    return step(&list->total, after) + before;
}

struct queue {
    word head;
    word tail;
    word count;
};

static struct queue ready;

EXPORT word waiting(void)
{
    return ready.head + ready.tail + ready.count;
}

/* The compiler does not know the address of `ready`; the image does, and bit 6
   of it is clear. So the text leaves out what is done when it is set, which is
   a part of the function and its whole code. */
EXPORT int start(struct list *list, int by)
{
    int first = step(&list->size, by);
    int bad = 0, i;
    ready.head = first;
    ready.tail = by;
    ready.count = 0;
    if (((word)&ready & 64) == 0)
        return first;
    complain("the queue is misplaced", first);
    for (i = 0; i < list->limit; i++) {
        bad += step(&list->items[i], by + bad);
        if (bad > list->total)
            complain("in start", bad * by);
    }
    list->total = bad;
    return bad - by;
}
