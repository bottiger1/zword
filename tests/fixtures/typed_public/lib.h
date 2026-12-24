// A library built without debug information: its PDB has the names alone.
struct Item { long long id, rank; Item *next; };
struct Small { int a, b; };
struct Large { long long a, b, c; };
enum Mode { Slow, Fast };
struct Root { int root; };

class Pool {
public:
    Item *first;
    int size;
    void add(Item *item);
    int count() const;
    static void trim(int most);
    Large sizes(int from);
};

// The flag that says whether to build Root is no part of its name.
struct Joined : virtual Root { int own; Joined(int own); };

void one(int a);
int link(Item *a, Item *b, const char *name, Item *last);
void scale(float by, int times);
void mode(Mode m, void (*done)(int));
void logged(const char *format, ...);
Small small(int a);
Large large(int a);
void whole(Small s);
void copy(char *__restrict to, int size);
void through(int (Pool::*member)() const);
void __vectorcall fast(int a);
void same_a(int a);
void same_b(int a, int b);
