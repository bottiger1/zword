// Parameters without a name before, between and after ones that have one, and
// locals of their types. Built by build.sh.
#define API extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)

extern "C" int _fltused = 0;
volatile int sink;
NOINLINE int note(int value) { return sink += value; }

struct Cell {
    int count;
    NOINLINE int take(int, int, int by);
};

// The first two have none.
int Cell::take(int, int, int by) {
    int left = note(by);
    return left + count;
}
API int take_from(Cell *cell) { return cell->take(1, 2, 3); }

API int on_event(int, int, int code) {
    const int twice = code * 2;
    note(twice);
    return twice + code;
}

// None has one.
API int no_name(int, int) {
    int first = note(1);
    int second = note(first);
    return first + second;
}

API int one_between(int before, int, int after) {
    int sum = before + after;
    note(sum);
    return sum - before;
}

// Two are on the stack.
API int every_other(int one, int, int three, int, int, int six) {
    note(one);
    note(three);
    return six;
}

API int of_floats(float, float share, int, int count) {
    note(count);
    return (int)share;
}

// The inner `width` is another variable than the parameter.
API int inner_name(int, int width, int) {
    int all = note(width);
    {
        int width = note(all);
        note(width + 1);
    }
    return all;
}
