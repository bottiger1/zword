// A number computed from a variable that the condition reading it gives its
// next value first. Built by build.sh.
struct Node {
    Node *next;
    float weight, load, limit;
    int count, mode;
    double total;
    float level[8];
    int kind[8];
};

#define EXPORT extern "C" __attribute__((visibility("default")))

EXPORT float converted_first(Node *p, Node *q, float a, float w, int v, int n) {
    int i = 0;
    do {
        float t = (float)v;
        q->load = a;
        if (p->level[1] > w || (v = p->kind[i]) > 2 || t < p->weight) {
            q->weight = (float)v;
            return t;
        }
        p = p->next;
    } while (++i < n);
    return (float)v;
}
