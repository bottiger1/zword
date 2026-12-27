// A library built without debug information: its PDB has the names alone.
struct Node { long long id; Node *next; };
struct Large { long long a, b, c; };
enum Mode { Slow, Fast };

template <class T> struct Arena {
    T *base;
    T *take(long long n);
};

// Each returns what its last call left in RAX, or a constant.
Node *fresh(int n);
const char *label(int n);
int number(int n);
unsigned char letter(int n);
bool ready(int n);
bool is_seen(int n);
bool passed(int n);
bool above(int n);
Mode mode(int n);
Node &nearest(int n);
long long both(int n);
float weight(int n);
void drop(int n);
int kept(Node *node);
Large large(int n);
// The same code: the linker keeps one of them for both names.
Node *merged_a(int n);
Large *merged_b(int n);
