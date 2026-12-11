/* Values a function stores and leaves in a return register. MSVC x64. */
int _fltused;

__declspec(dllimport) int pick(int a, int b);

struct node {
    char pad[0x64];
    unsigned attr;
    char pad2[0x60];
    int place;
};

/* void: on several paths the place it stores is left in EAX. */
__declspec(dllexport) void inherit(struct node *self, struct node *first, struct node *second)
{
    if (first && second) {
        self->attr = first->attr | second->attr;
        if (first->place == second->place)
            self->place = first->place;
        else if (first->place == 0)
            self->place = second->place;
        else if (second->place == 0)
            self->place = first->place;
        else if (pick(0, 100) < 50)
            self->place = first->place;
        else
            self->place = second->place;
    } else if (first) {
        self->attr = self->attr | first->attr;
        if (self->place == 0)
            self->place = first->place;
    }
}

struct source;
struct source_ops {
    void *reserved;
    float (*uniform)(struct source *, float, float);
};
struct source {
    struct source_ops *ops;
};
struct clock {
    float pad[3];
    float now;
};
__declspec(dllexport) struct source *g_source;
__declspec(dllexport) struct clock *g_clock;

struct actor {
    char pad[0x40];
    struct actor *group;
    char pad2[0x40];
    float wait;
    int level;
};

__declspec(noinline) void group_heard(struct actor *group, int level, float until)
{
    group->level = level;
    group->wait = until;
}

/* void: the time it stores, made from a call's float result, stays in XMM0. */
__declspec(dllexport) void heard(struct actor *self, int level, float duration)
{
    self->wait = g_clock->now + duration + g_source->ops->uniform(g_source, 1.5f, 2.0f);
    self->level = level;
    if (self->group)
        group_heard(self->group, level,
                    g_clock->now + duration + g_source->ops->uniform(g_source, 1.5f, 2.0f));
}

/* Counter-cases, proven: values computed for the return alone. */
__declspec(dllexport) int plus1(int v)
{
    return v + 1;
}

__declspec(dllexport) float twice(float x)
{
    return x * 2.0f;
}
