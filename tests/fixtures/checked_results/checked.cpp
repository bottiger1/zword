// Functions with a buffer, whose stack cookie cl checks (/GS) between the
// result and the return, called from an export that ignores what they return.
// Built by build.sh; never run.
#define API extern "C" __declspec(dllexport)
#define OTHER __declspec(noinline)

struct Item {
    int count, limit;
    unsigned char bytes[16];
    void (*fill)(Item *, char *);
};
int seen;

// int, 0 or 1 in a register kept over the calls.
OTHER int has_byte(Item *p, int k) {
    char buffer[48];
    int found = 0;
    for (int i = 0; i < p->count; i++) {
        p->fill(p, buffer);
        if (buffer[i & 31] == k) {
            found = 1;
            break;
        }
        seen += i;
    }
    p->fill(p, buffer);
    return found;
}

// bool, a constant at one exit and a comparison at the others.
OTHER bool within(Item *p, int *limits, int k) {
    char buffer[48];
    for (int i = 0; i < p->count; i++) {
        p->fill(p, buffer);
        if (p->bytes[i & 15] >= buffer[i & 31])
            return !limits || limits[4] == 0;
        if (buffer[3] == k) {
            p->fill(p, buffer);
            return false;
        }
    }
    return !limits || limits[4] == 0;
}

// int, 0 at the only exit: `xor eax, eax` before the check.
OTHER int fill_twice(Item *p) {
    char buffer[48];
    p->fill(p, buffer);
    p->fill(p, buffer);
    seen = buffer[p->limit & 31];
    return 0;
}

// int, 0 on both ways, each cleared for itself or in the end they share.
OTHER int fill_again(Item *p, int k) {
    char buffer[48];
    p->fill(p, buffer);
    if (buffer[1] == k) {
        p->fill(p, buffer);
        return 0;
    }
    seen += buffer[2];
    return 0;
}

// A pointer: the parameter.
OTHER Item *filled(Item *p, int k) {
    char buffer[48];
    p->fill(p, buffer);
    p->count = buffer[k & 31];
    return p;
}

// void: RAX holds what the store took.
OTHER void copy_byte(Item *p, int k) {
    char buffer[48];
    p->fill(p, buffer);
    p->limit = buffer[k & 31] * k;
}

// void: RAX holds what the call left.
OTHER void fill_last(Item *p) {
    char buffer[48];
    p->fill(p, buffer);
    seen = buffer[p->limit & 31];
    p->fill(p, buffer);
}

// void: RAX holds what the loop left.
OTHER void clear_all(Item *p, int n) {
    char buffer[48];
    p->fill(p, buffer);
    for (int i = 0; i < n; i++)
        p[i].count = buffer[i & 31];
    p->limit = 0;
}

// void: a flag of the function's own, in a register where a branch tests it.
OTHER void mark_found(Item *p, int k) {
    char buffer[48];
    p->fill(p, buffer);
    int found = 0;
    for (int i = 0; i < k; i++)
        if (buffer[i & 31] == k)
            found = 1;
    if (found)
        p->limit = found;
}

API int calls_all(Item *p, int *limits, int k) {
    has_byte(p, k);
    seen = 1;
    within(p, limits, k);
    seen = 2;
    fill_twice(p);
    seen = 7;
    fill_again(p, k);
    seen = 8;
    filled(p, k);
    seen = 3;
    copy_byte(p, k);
    seen = 4;
    fill_last(p);
    seen = 5;
    clear_all(p, k);
    seen = 6;
    mark_found(p, k);
    seen = 9;
    return k;
}
