// Locals in the frame: objects, arrays, scalars, a union, and slots two
// variables share. Nothing here is ever run.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif

struct Pair {
    float a, b;
};
struct Trio {
    int x, y, z;
};
struct Box {
    int width;
    int height;
    Pair corner;
    Box(int side);
};
struct Item {
    int id;
    Pair at;
    int count;
    Item *next;
};
union Word {
    int whole;
    float real;
};

volatile int sink;
volatile float fsink;

NOINLINE void fill(float *to) { to[0] = fsink; to[1] = 1; }
NOINLINE void pair(Pair *to) { to->a = fsink; to->b = 2; }
NOINLINE void trio(Trio *to) { to->x = sink; to->y = 2; to->z = 3; }
NOINLINE void word(Word *to) { to->whole = sink; }
NOINLINE void read_int(int *to) { *to = sink; }
NOINLINE Box::Box(int side) { width = side; height = 2 * side; corner.a = 1; corner.b = 2; }

// An object with a constructor.
EXPORT int boxed(int side) { Box box(side); return box.width * box.height; }
// An array.
EXPORT float array(int n) { float values[2]; fill(values); return values[0] + values[1] * n; }
// Two objects of two scopes, which the optimizer puts in the same bytes.
EXPORT float shared(int n) {
    float result;
    if (n > 2) {
        Pair both;
        pair(&both);
        result = both.a * both.b;
    } else {
        Trio three;
        trio(&three);
        result = (float)(three.x + three.y * three.z);
    }
    return result;
}
// Two types of the same bytes: no member is named.
EXPORT int either(int n) { Word bits; word(&bits); return bits.whole + (bits.real > 1.0f) + n; }
// A scalar whose address is taken, and two that are not.
EXPORT int total(int n) {
    int got = 0;
    int sum = 0;
    for (int i = 0; i < n; i++) {
        read_int(&got);
        sum += got;
    }
    return sum;
}
// The address of a member does not change the pointer.
EXPORT int linked(Item *item) {
    Item *next = item->next;
    if (!next) return 0;
    pair(&next->at);
    next->count = 3;
    return next->id;
}
// A test declares it without its second parameter.
EXPORT int counted(Item *item, int by) { item->count += by; return item->id; }
