// Built as two parts that the linker puts one after the other: a class, and
// an array of functions that code uses only with a number.
#if PART == 1

struct Typed {
    virtual int only(int);
    int number;
};
int Typed::only(int by) { return number + by; }
extern "C" __declspec(dllexport) Typed *make_typed() { return new Typed; }

#else

int one(int by) { return by * 3 + 7; }
int two(int by) { return by * 5 - 9; }
int three(int by) { return (by ^ 3) * 11; }
extern int (*const array[3])(int);
int (*const array[3])(int) = {one, two, three};
int counts[8], others[8];
// With more than one global variable the compiler takes the address of the
// image and adds the distance of each.
extern "C" __declspec(dllexport) int pick(unsigned char at) {
    counts[at & 3]++;
    return array[at % 3](others[at & 7]);
}

#endif
