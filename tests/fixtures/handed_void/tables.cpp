// Tables of functions the program hands `_initterm` itself and uses in another way as well. The runtime drops
// what the functions return, the other use reads it: the image does not prove that they return nothing.
typedef void(__cdecl *Init)(void);
extern "C" __declspec(dllimport) void __cdecl _initterm(Init *, Init *);
#define NI __declspec(noinline)
#define API extern "C" __declspec(dllexport) NI

struct Node { int used; Node *next; };
typedef Node *(*Make)(void);
volatile int seen;
Node *volatile first;

// Each returns the node it marks; what is left in RAX is the result.
#define MAKE(name, number) NI static Node *name(void) { Node *n = first; n->used = number; return n; }

// Another module imports the table and calls through it.
MAKE(shared_a, 1)
MAKE(shared_b, 2)
extern "C" __declspec(dllexport) Make shared[3] = { 0, shared_a, shared_b };
API void start_shared(void) { _initterm((Init *)shared, (Init *)(shared + 3)); }

// Only the runtime has this one.
NI static void quiet_a(void) { Node *n = first; n->used = 3; }
NI static void quiet_b(void) { Node *n = first; n->used = 4; n->next = 0; }
static Init quiet[3] = { 0, quiet_a, quiet_b };
API void start_quiet(void) { _initterm(quiet, quiet + 3); }

// `walked[i]()` beside a switch and another array: the code adds the offset of the table from the image's
// start to that start.
MAKE(walked_a, 5)
MAKE(walked_b, 6)
static Make walked[3] = { 0, walked_a, walked_b };
int other[64];
API void start_walked(void) { _initterm((Init *)walked, (Init *)(walked + 3)); }
API int walk(unsigned i) {
    switch (i) {
    case 0: seen = 3; break;
    case 1: seen = 11; break;
    case 2: seen = 7; break;
    case 3: seen = 91; break;
    case 4: seen = 5; break;
    case 5: seen = 17; break;
    }
    other[i] = other[i + 1] + 1;
    return walked[1 + (i & 1)]()->used;
}

// Part of a structure other code has the address of.
struct Module { int id; int count; Make make[2]; int tail; };
MAKE(part_a, 7)
MAKE(part_b, 8)
static Module module = { 1, 2, { part_a, part_b }, 3 };
Module *volatile current = &module;
API void start_part(void) { _initterm((Init *)module.make, (Init *)(module.make + 2)); }
API int use_part(int i) { return current->make[i]()->used; }
