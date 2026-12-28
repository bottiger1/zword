// Parameters that are `const` or `volatile` in the definition and not in the
// declaration before it, or the other way round. Built by build.sh.
#define API extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)

struct Cell {
    int count;
    float weight;
    Cell *next;
    NOINLINE void add(int by, Cell *after);
};

// Passed by the address of a copy, though it has four bytes.
struct Handle {
    int index;
    Handle(const Handle &other);
};

API int put(Cell *cell, int amount, float weight);
API int differ(int from, int to, const Cell *cell);
API int wait_for(int turns, Cell *cell);
API int total(const int first, Cell *const cell);
API int index_of(Handle handle, int step);

extern "C" int _fltused = 0;
int sink;

Handle::Handle(const Handle &other) : index(other.index) { sink++; }

void Cell::add(const int by, Cell *const after) {
    count += by;
    next = after;
}

API int put(Cell *const cell, const int amount, const float weight) {
    cell->count = amount;
    cell->weight = weight;
    return cell->count + sink;
}

// Two of one type: the registers say which is which.
API int differ(const int from, int to, const Cell *const cell) {
    return (from - to) * cell->count;
}

API int wait_for(volatile int turns, Cell *cell) {
    while (turns > 0)
        turns = turns - cell->count;
    return cell->count;
}

API int total(int first, Cell *cell) { return first + cell->count; }

API void link(Cell *cell, const int by) { cell->add(by, cell->next); }

API int index_of(Handle handle, const int step) {
    return handle.index * step;
}
