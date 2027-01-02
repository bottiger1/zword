// Functions that end in a call of a function that returns nothing, and some
// that return a value in nearly the same code. Built by build.sh.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define OWN static __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#define OWN static __attribute__((noinline))
#endif

struct Node {
    int count;
    int limit;
    Node *next;
    float scale;
};

volatile int seen;

// Returns without having touched the return register where there is no node.
OWN void note(Node *node) {
    if (node) {
        seen = node->count + node->limit;
        node->limit = 3;
    }
}
// Writes the return register nowhere.
OWN void mark(Node *node) { node->count = 1; }
OWN long long weigh(Node *node) { seen = node->count; return node->limit * 7LL; }
OWN bool odd(Node *node) { seen = 2; return node->count & 1; }
OWN float half(Node *node) { seen = 5; return node->scale * 0.5f; }

// Void, each ending in a call or a jump to one that returns nothing.
API void note_next(Node *node) { node->limit = 1; note(node->next); }
API void note_later(Node *node) { seen = 3; note_next(node->next); }
API void note_either(Node *node, int later) {
    if (later) note_later(node);
    else note_next(node);
}
API void note_copy(Node *node) {
    Node copy[2];
    copy[0] = *node;
    note(copy);
    seen = copy[1].count;
    note(node);
}
// One way out hands on a value the function made no use of, the other
// nothing.
API void weigh_or_note(Node *node, int which) {
    seen = 1;
    if (which) weigh(node);
    else note(node);
}

// A number, set after or kept over the call.
API int zero_after(Node *node) { note(node); return 0; }
API int count_after(Node *node) { note(node); return node->count; }
API int weight_kept(Node *node) { int weight = (int)weigh(node); note(node); return weight; }
// GCC keeps x in the return register over the call of `mark`, which does
// not touch it.
API int kept_over_mark(int x, Node *node) { seen = x; mark(node); return x; }
API Node *node_after(Node *node) { note(node); return node; }
API int weight_or_five(Node *node, int which) {
    if (which) { mark(node); return 5; }
    return (int)weigh(node);
}
API bool noted(Node *node) { if (!node) return false; note(node); return true; }

// A number, handed on: the code of a function that returns nothing.
API long long weigh_last(Node *node) { seen = 9; return weigh(node); }
API bool odd_last(Node *node) { seen = 9; return odd(node); }
API float half_last(Node *node) { seen = 9; return half(node); }
// The first weight that is not zero.
API int first_weight(Node *node) {
    int weight = (int)weigh(node);
    if (weight) return weight;
    return (int)weigh(node->next);
}

API void use_all(Node *node, int *out) {
    out[0] = (int)weigh(node) + 1;
    out[1] = odd(node);
    out[2] = (int)(half(node) + 1);
}
