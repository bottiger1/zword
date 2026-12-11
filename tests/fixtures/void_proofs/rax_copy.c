/* A doubly linked list of slots with a sentinel at index ~0u. */
struct node { unsigned next, prev, value, pad[5]; };
struct list { void *owner; struct node *nodes; long count; unsigned head; };

/* Returns nothing. GCC copies `l` to RAX at the entry; the sentinel's path
   reads the copy nowhere, the other paths read it as `l`. */
__attribute__((noinline)) void list_unlink(struct list *l, unsigned i)
{
    if (i == ~0u) {
        l->nodes[i].prev = ~0u;
        unsigned head = l->head;
        l->nodes[i].next = ~0u;
        if (head != ~0u)
            l->nodes[i].next = ~0u;
        return;
    }
    unsigned prev = l->nodes[i].prev;
    if (prev != ~0u) {
        l->nodes[i].prev = l->nodes[prev].next;
        unsigned next = l->nodes[prev].next;
        if (next != ~0u)
            l->nodes[next].value = i;
        l->nodes[prev].value = l->nodes[i].value;
    }
    if (i == l->head) {
        l->head = prev;
        return;
    }
    l->nodes[i].next = ~0u;
}

/* Returns a value its only caller ignores. */
__attribute__((noinline)) int list_reset(struct list *l)
{
    l->owner = 0;
    return (int)l->count + 1;
}

__attribute__((visibility("default"))) void list_drop(struct list *l, unsigned i)
{
    list_unlink(l, i);
    list_reset(l);
    l->count = 0;
}
