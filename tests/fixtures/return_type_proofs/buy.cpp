/* A tree insert that takes its node from a helper (bn_buy): the helper
 * allocates the node, calls a failure routine when the allocation fails,
 * fills the links and returns the node in RAX, which both inserts read.
 * The routine does return as far as the image shows; only the caller
 * says it does not (`__assume(0)`), so on that path the code runs on into
 * the links with RDX as the call left it. Built by build.sh; see
 * README.md. */
#include <new>
#define X extern "C" __declspec(dllexport)
#define N __declspec(noinline)

struct bn_node {
    bn_node *left, *right, *parent;
    long key;
    short color;
};

typedef void (*bn_handler)(int);
X bn_handler volatile bn_escape = 0;
X char bn_pool[4096] = {1};
X long volatile bn_used = 0;

X N void *bn_alloc(unsigned long size) {
    long at = bn_used;
    if (at + (long)size > (long)sizeof bn_pool)
        bn_escape(4);
    bn_used = at + (long)size;
    return bn_pool + at;
}

X N void bn_fail(void) {
    bn_escape(1);
    bn_escape(2);
}

static N bn_node *bn_buy(bn_node **head) {
    bn_node *node = 0;
    try {
        node = (bn_node *)bn_alloc(sizeof *node);
        if (!node) {
            bn_fail();
            __assume(0);
        }
    } catch (...) {
        bn_escape(5);
        throw;
    }
    new (&node->left) (bn_node *)(*head);
    new (&node->right) (bn_node *)(*head);
    new (&node->parent) (bn_node *)(*head);
    return node;
}

X N bn_node *bn_insert(bn_node **head, const long *key) {
    bn_node *node = bn_buy(head);
    node->color = 0;
    node->key = *key;
    return node;
}

X N bn_node *bn_insert_red(bn_node **head, const long *key) {
    bn_node *node = bn_buy(head);
    node->color = 1;
    node->key = *key + 1;
    return node;
}
