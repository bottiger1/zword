// Parameters that arrive on the stack, in functions that use their slots for
// something else later, and in functions that add an index to an address of
// their frame.

#define EXPORT extern "C" __declspec(dllexport)
#define KEPT __declspec(noinline)

extern "C" void *_alloca(unsigned __int64);
#pragma intrinsic(_alloca)

enum Side { SIDE_LEFT = 1, SIDE_RIGHT = 2 };

struct Item {
    int id;
    float weight;
};

struct Seen {
    char digit[8];
};

extern "C" int _fltused = 0;

EXPORT KEPT void read_numbers(int *numbers, int count) {
    for (int i = 0; i < count; i++) numbers[i] = i * 3;
}
EXPORT KEPT float weigh(float value, int times) {
    return value * (float)times;
}
EXPORT KEPT void touch(int *value) {
    *value += 1;
}
EXPORT KEPT int digits(Seen seen, int more) {
    return seen.digit[0] + 3 * seen.digit[1] + 7 * seen.digit[2] + more;
}

// Every kind of parameter; the slot of the first gets another value.
EXPORT float all_kinds(int a, int b, int c, int d, volatile float scale, Side side, const Item *list, Item &origin,
                       bool only) {
    float sum = weigh(scale, d);
    scale = sum;
    touch(&a);
    if (side == SIDE_RIGHT) sum += list->weight;
    if (only) sum += origin.weight;
    return sum + (float)(a + b + c) + scale;
}

// The address of a parameter goes to a callee: what it holds after is not
// what the caller passed.
EXPORT int changed_by_callee(int a, int b, int c, int d, int count) {
    touch(&count);
    return count + a + b + c + d;
}

// The parameter gets another value on one of two ways.
EXPORT int set_on_one_way(int a, int b, int c, int d, volatile int count) {
    if (a > b) count = c;
    return d + count;
}

// And one it always gets, after its last use.
EXPORT int set_later(int a, int b, int c, int d, volatile int count) {
    int number = count;
    touch(&number);
    count = number * d;
    touch(&number);
    return count + a + b + c + number;
}

// The index has a bias, which the compiler takes off the address of the slot:
// what it is added to is below the return address, and what it writes is the
// parameter.
EXPORT int mark(int a, int b, int c, int d, Seen seen, const char *text) {
    while (*text) seen.digit[*text++ - '0'] = 1;
    return digits(seen, a + b + c + d);
}

// The same address, where the index stays in the frame.
EXPORT int beside_an_array(int a, int b, int c, int at, volatile int count) {
    int numbers[16];
    read_numbers(numbers, 16);
    int first = count;
    count = numbers[at];
    touch(numbers);
    return count + first + a + b + c;
}

// A frame whose size the function computes.
EXPORT int computed_size(int a, int b, int c, int count, float scale, int extra) {
    int *numbers = (int *)_alloca((unsigned __int64)count * 4);
    read_numbers(numbers, count);
    return (int)weigh(scale, numbers[a]) + extra + b + c;
}
