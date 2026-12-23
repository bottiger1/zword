// A library in two releases. LEVEL 2 puts new variables beside others, which
// moves them and changes nothing of the functions that use them.
#ifdef _MSC_VER
#define DATA extern "C" __declspec(dllexport)
#define CODE extern "C" __declspec(dllexport)
#define ALONE __declspec(noinline)
#define ALIGNED __declspec(align(64))
#else
#define DATA extern "C" __attribute__((visibility("hidden")))
#define CODE extern "C"
#define ALONE __attribute__((noinline))
#define ALIGNED alignas(64)
#endif
#define LATER (LEVEL - 1)
extern "C" {
#ifdef _MSC_VER
__declspec(noinline) int number(int x) { return x; }
__declspec(noinline) void show(const char *) {}
__declspec(noinline) void order(const int *, const int *) {}
__declspec(noinline) int add(int a, int b) { return a + b; }
#else
int number(int);
void show(const char *);
void order(const int *, const int *);
int add(int, int);
#endif
}

DATA int left[4] = {1, 2, 3, 4};
#if LEVEL > 1
DATA int new_left[4] = {9, 9};
#endif
DATA int many[100] = {5, 6};
#if LEVEL > 1
DATA int new_right[4] = {9, 8};
#endif
DATA int right[4] = {7, 8};

// The same source in both releases: many and its end.
CODE void order_all() { order(many, many + 100); show("all"); }
CODE void order_some(int k) { show("some"); order(many, many + 100); number(k); }
CODE int is_inside(int *p) { return p >= many && p < many + 100; }
#if LEVEL > 1
CODE void order_new() { order(new_left, new_right); }
#endif

// What these two use is another in release 2.
DATA int first_list[64] = {1, 2, 3};
DATA int second_list[64] = {4, 5, 6};
#define LIST (LATER ? second_list : first_list)
CODE int list_sum(int k) { return LIST[0] * 3 + LIST[1] + k; }
CODE int list_product(int k) { return LIST[0] * LIST[1] - k; }

// One address in release 1, where the linker folds equal functions.
CODE ALONE int seven(int a) { return add(a, 3) * 7; }
CODE ALONE int seven_more(int a) { return add(a, 3) * 7 + LATER * (a >> 3); }
CODE int by_seven(int a) { return seven(a) + 1; }
CODE int more_twice(int a) { return seven_more(a + 5) * 3; }
CODE int more_told(int a) { show("more"); return seven_more(a + 7); }

// tail begins where body ends, and holds something else in release 2.
DATA int tail[4] = {5, 6 + LATER, 7};
DATA int body[52] = {1, 2};
CODE void order_body(int k) { order(body, body + 52); number(k + LATER); }
CODE int tail_entry() { return tail[1] * 5 + tail[2]; }

// A table that is the same, with pointers to one that is not.
struct Row {
    const char *name;
    const int *list;
};
DATA ALIGNED const int gap[5] = {1, 1, 1, 1, 1};
DATA ALIGNED const int listed[5] = {1, 2, 3 + LATER, 4, 5};
DATA const Row rows[2] = {{"first", listed}, {"second", listed + 1}};
DATA Row open_rows[2] = {{"first", listed}, {"second", listed + 1}};
CODE int row_value(int i) { return *rows[i].list + gap[i]; }
CODE int open_value(int i) { return *open_rows[i].list + 1; }
