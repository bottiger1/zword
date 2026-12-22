// Leaves without unwind data that a profile-guided build splits: the last
// jump of the hot part goes to a cold part far away. EDIT 1 changes only the
// cold part of `walk`, EDIT 2 only the cold part of `flag`. `~Held` has the
// shape of `flag` and is split too; the FH4 table of `use` names it.
#include <stdlib.h>
#define NOINLINE __declspec(noinline)

struct Node {
    Node *next;
    int type, use;
    int key[8];
};

volatile int g, h;

// The cold part jumps back to the common end.
NOINLINE int walk(Node *p, int m)
{
    Node *r = p->next;
    if (m != 1) {
        if (p->use == 7) {
            if (p->key[0] != 5)
                if (p->key[1] != 6)
                    if (p->key[2] != 9)
                        if (r->type == 0x14) {
                            if (r->key[2] == m && (r = r->next) != 0 && r->key[4] == 0x10)
                                return EDIT == 1 ? 78 : 77;
                        }
        }
    }
    h = m;
    g = p->key[3];
    return p->key[5] + p->use;
}

// The cold part returns.
NOINLINE int flag(Node *p, int m)
{
    if (p->use) {
        if (p->use == 3) return 0;
        if (p->type == 5) return 0;
        if (p->key[0] == 77) return 0;
        if (p->key[1] == 78) return 0;
        if (p->key[2] < 1000000) return 0;
        if (p->key[3] == m) return 0;
        g = m;
        return p->key[4] == (EDIT == 2 ? 8 : 6);
    }
    return 0;
}

// A loop whose exit is cold.
NOINLINE int find(Node *p, int m)
{
    Node *r = p;
    int c = 0;
    for (;;) {
        if (r->type == m) return c;
        c++;
        r = r->next;
        if (!r) {
            g = c;
            h = m;
            return p->key[1] * c;
        }
    }
}

struct Held {
    Node *p;
    int m;
    NOINLINE ~Held()
    {
        if (p->use) {
            if (p->use == 3) return;
            if (p->type == 5) return;
            if (p->key[0] == 77) return;
            if (p->key[1] == 78) return;
            if (p->key[2] < 1000000) return;
            if (p->key[3] == m) return;
            g = m;
            h = p->key[4] * 6;
        }
    }
};

NOINLINE void may_throw(int n)
{
    if ((n & 63) != 62)
        throw n;
    g = n;
}

NOINLINE void use(Node *p, int m, int n)
{
    Held held{p, m};
    may_throw(n);
    h = n;
}

int main(int argc, char **argv)
{
    int n = argc > 1 ? atoi(argv[1]) : 0;
    long long sum = 0;
    static Node a[4];
    for (int i = 0; i < 4; i++) {
        a[i].next = &a[(i + 1) & 3];
        a[i].type = i;
        a[i].key[2] = i;
    }
    for (int i = 0; i < n; i++) {
        Node *p = &a[i & 3];
        int rare = (i & 15) == 3;
        p->use = rare ? 7 : 0;
        p->key[0] = (i & 31) == 3 ? 5 : 1;
        p->key[1] = i % 11;
        sum += walk(p, rare ? 0 : 1) + find(p, 3 - (i & 1)) + flag(p, i);
        try {
            use(p, i, i);
        } catch (int caught) {
            h = caught;
        }
    }
    return (int)sum & 1;
}
