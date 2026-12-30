// Results no caller uses: GCC leaves the return out of the copy it makes of
// such a function (ipa-sra, `total.isra.0`), and DWARF still gives the copy
// the prototype of the function here. Built by build.sh into
// cloned_results.so (GCC).
#define API extern "C" __attribute__((visibility("default")))
#define APART static __attribute__((noinline))

struct Part { float x, y, z; int n; Part *next; double d; };
int uses;

APART float total(Part *part, float by) {
    float sum = 0;
    for (Part *p = part; p; p = p->next) { p->y = p->x * by; sum += p->y; }
    return sum;
}

APART double keep(Part *part, float by) {
    double scaled = part->d * by;
    part->d = scaled + 1;
    part->z = (float)scaled * 3;
    return scaled;
}

API void totals(Part *part, float by) { total(part, by); total(part->next, by * 2); }
API void keeps(Part *part, float by) { keep(part, by); keep(part->next, by); }

// Unchanged, though DWARF describes it as an instance too: it is inlined in
// the function after it.
API float reach(const Part *part) { uses++; return part->x + part->y; }
API float reach_twice(const Part *part) { return reach(part) * 2.0f; }
