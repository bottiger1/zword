// See README.md. Every function is exported; none is ever run.
#define API extern "C" __declspec(dllexport)
#define CALL extern "C" __declspec(dllexport) __declspec(noinline)

extern "C" int _fltused = 0;
volatile int g_sink;
volatile float g_number;

struct Item {
    int id;
    const char *name;
    float weight;
    virtual void grow(int steps, float by, double most);
};

CALL int same(const char *a, const char *b) {
    while (*a && *a == *b)
        ++a, ++b;
    return g_sink = *a == *b;
}
CALL int counted(const char *a, const char *bytes, int size) {
    int sum = *a;
    for (int i = 0; i < size; ++i)
        sum = sum * 31 + bytes[i];
    return g_sink = sum;
}
CALL int between(const char *at, const char *end) {
    int sum = 0;
    for (; at != end; ++at)
        sum += *at;
    return g_sink = sum;
}
CALL int is_a(const Item *item, const char *name) { return g_sink = item->name[0] == name[0]; }

// Behind the array below, where its end is the address of the literal.
API int beside(const Item *item) { return item->name == "beside" || is_a(item, "beside"); }

// The same literal is compared with, and read by a function.
API int member(const Item *item) { return item->name == "door_rotating" || is_a(item, "door_rotating"); }
API int copied(const Item *item) {
    const char *name = item->name ? item->name : "nobody";
    if (name == "window" || same(name, "window"))
        return 1;
    if (name != "say \"hi\" \\ %s\n" && !same(name, "say \"hi\" \\ %s\n"))
        return 2;
    return 3;
}

// The address is compared alone.
API int alone(const Item *item) { return item->name == "lonely" ? 4 : 5; }

extern const char none[] = "none at all";

// The end of an array, and the literal the linker puts there.
static const char digits[8] = {'0', '1', '2', '3', '4', '5', '6', '7'};
API int ends(const Item *item) { return item->name != digits + 8 && between(item->name, digits + 8); }
API int walks(const char *at) {
    int sum = same(at, "first behind");
    for (const char *p = digits; p != digits + 8; ++p)
        sum += between(p, digits + 8);
    return sum;
}
// The end of a literal.
API int steps(void) {
    const char *text = "abcdefg";
    int sum = 0;
    for (const char *p = text; p != text + 8; ++p)
        sum += between(p, text + 8);
    return sum;
}
API int behind(void) { return same("abcdefg", "second behind"); }

// An array with a name, and a literal that goes on behind a NUL.
API int is_none(const char *text) { return text == none || same(text, none); }
API int goes_on(const Item *item) {
    return item->name == "abc\0def" || counted(item->name, "abc\0def", 8);
}
API int some_of(const Item *item) {
    return item->name == "abcd\0ef" || counted(item->name, "abcd\0ef", item->id);
}

// What takes it may write there: no `const`.
CALL int fill(char *text) { return g_sink = text[0]; }
API int writes(const Item *item) { return item->name == "brush" || fill((char *)"brush"); }

// Zeros passed as numbers.
CALL float mix(int count, float a, double b, float c, float d) { return g_number = count + a + (float)b + c + d; }
CALL float first(float a, int count, double b) { return g_number = count + a + (float)b; }
CALL int bits(int a, int b) { return g_sink = a + b; }
void Item::grow(int steps, float by, double most) { g_number = steps + by + (float)most; }
API float zeros(Item *item) {
    item->grow(0, 0.0f, 0.0);
    return mix(0, 0.0f, 0.0, -0.0f, 0.0f) + first(0.0f, 0, 0.0) + bits(0, 0);
}
