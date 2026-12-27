// With debug information: the PDB has the prototype of each.
#include "lib.h"
#define API extern "C" __declspec(dllexport)
extern "C" void *(*volatile source)(long long);
extern "C" volatile int seen;

API Node *stated(int n) { if (n == 0) return nullptr; seen = n + 20; return (Node *)source(n); }
API void stated_drop(int n) { seen = n + 21; source(n); }
API long long all(int n, Arena<char> *chars, Arena<Node> *nodes) {
    Node *node = fresh(n);
    node->next = nodes->take(n);
    drop(n);
    Large l = large(n);
    return node->id + label(n)[0] + number(n) + letter(n) + ready(n) + passed(n) + above(n) + mode(n)
        + nearest(n).id + both(n) + (int)weight(n) + l.c + chars->take(n)[1]
        + kept(node) + merged_a(n)->id + merged_b(n)->c;
}
