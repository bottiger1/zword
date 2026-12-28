// Local variables the optimiser keeps in registers. `sink` and `next` are
// opaque: what is live over a call has a register of its own.
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)

struct node {
    int value;
    int weight;
    node *link;
    short half;
};

extern "C" {
int _fltused;
volatile int last;
int limit;
APART int next(int a) { last = a; return last * 3 + 1; }
APART void sink(int a) { last = a; }
APART void sink_long(__int64 a) { last = (int)(a >> 32); last = (int)a; }
APART __int64 wide(int a) { last = a; return ((__int64)last << 32) + last; }
APART void both(int a, int b) { last = a; last = b; }
APART node *find(int a) { last = a; return (node *)(__int64)last; }
APART void last_node(node *at) { last = at->value; }
APART void change(int *at) { *at = last; }
APART int step(int a) { last = a; return last + 2; }
APART float part_of(int a) { last = a; return last * 0.5f; }
APART void sink_float(float a) { last = (int)a; }
}

// Counted by hand: two variables, each set twice.
API int walked(node *head) {
    int seen = 0;
    int total = 0;
    for (node *at = head->link; at; at = at->link) {
        seen++;
        total += at->value;
        both(seen, total);
    }
    return total + seen;
}

// Three variables of calls.
API int results(int a, int b) {
    int low = next(a);
    int high = next(b);
    both(low, high);
    node *owner = find(low + high);
    sink(owner->value);
    both(low, high);
    return owner->weight;
}

// Two variables called `part` that live one after the other, and one called
// `part_2` beside them.
API int scopes(int a, int part_9) {
    int part_2 = next(part_9);
    if (a > 3) {
        int part = next(a);
        both(part, part_2);
        sink(part);
        a = 0;
    }
    int kept = next(a + 7);
    {
        int part = next(kept);
        both(part, part_2);
        both(part, kept);
        sink(part);
    }
    return part_2;
}

// The inner variable has the parameter's name.
API int shadowed(int depth) {
    sink(depth);
    int outer = 0;
    {
        int depth = next(5);
        both(depth, depth);
        outer = next(depth);
        sink(depth);
    }
    both(outer, depth);
    return outer;
}

// Names the text cannot say, or has for something else.
API int refused(node *p, int a) {
    int min = next(a);
    int $cost = next(min);
    int v2 = next($cost);
    int step = next(v2);
    int limit = next(step);
    int uint32_t = next(limit);
    both(min, $cost);
    both(v2, step);
    both(limit, uint32_t);
    ::limit = ::step(min + $cost + v2 + step + limit + uint32_t);
    return min ^ $cost ^ v2 ^ step ^ limit ^ uint32_t;
}

API int refused_too(int a) {
    int sub_10 = next(a);
    int frame = next(sub_10);
    int stack_28 = next(frame);
    int counted_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_ = next(stack_28);
    int \u00e9tage = next(counted_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_);
    both(sub_10, frame);
    both(stack_28, counted_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_);
    both(\u00e9tage, counted_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_);
    return sub_10 ^ frame ^ stack_28 ^ counted_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_with_a_long_name_ ^ \u00e9tage;
}

// The compiler counts these rounds from 8 down to 1.
API void rounds(int a) {
    for (int turn = 0; turn < 8; turn++) {
        sink(a);
    }
}

// `rest` is set to a value made in its own register, of another variable's.
API int steps(node *p, int a) {
    int mask = p->value;
    sink(a);
    if (mask * 2 / 7 > p->half) return a;
    int rest = mask & 7;
    do {
        sink(next(rest));
        rest--;
    } while (rest > 0);
    return a;
}

// Both values of `was` are still read after the second is made.
API int kept(int a) {
    int was = next(a);
    int old = was;
    was = next(was);
    both(old, was);
    was = was * 5;
    both(was, old);
    return was - old;
}

// Each pass of the unrolled loop adds up two sums.
API int adds(int *list, int count) {
    int sum = 0;
    for (int i = 0; i < count; i++) sum += list[i] * i;
    return sum;
}

static __forceinline int helper(int a) {
    int part = next(a);
    int seen = next(part);
    both(part, seen);
    return part - seen;
}

// The inlined function has variables of the same names.
API int inlined(int a) {
    int seen = next(a);
    int other = helper(seen);
    both(seen, other);
    return other;
}

API float ratio(node *p, int count) {
    float top = 0.0f;
    for (int i = 0; i < count; i++) {
        float cur = (float)p[i].weight;
        sink(i);
        top += cur * cur;
        sink((int)cur);
    }
    return top;
}

API int cases(int a) {
    int kind = next(a);
    int answer;
    switch (kind) {
    case 0: answer = next(1); break;
    case 1: answer = next(kind + 5); break;
    case 2: answer = 9; break;
    case 3: answer = next(2) + 1; break;
    default: answer = step(kind); break;
    }
    both(answer, kind);
    return answer;
}

// Both arms end alike: the compiler makes one end of them and keeps the
// record of one variable.
API int arms(node *p, int kind) {
    switch (kind) {
    case 0: {
        int first = next(p->value);
        sink(first);
        p->weight = first;
        break;
    }
    case 1: {
        int second = next(p->weight);
        sink(second);
        p->weight = second;
        break;
    }
    case 2: {
        int third = step(p->half);
        both(third, kind);
        break;
    }
    }
    return p->value;
}

// `changing` lives in memory, `before` in a register.
API int aliased(node *p, int a) {
    int changing = next(a);
    int before = changing;
    change(&changing);
    sink(before);
    sink(changing);
    return before + p->value;
}

// The compiler may add 8 before the rest of the sum, or take the 1 away
// where the sum is read.
API int sums(node *p, int a, int b) {
    int old = next(a);
    int partial = old;
    if (p->value > b) partial = b ^ old;
    sink(b);
    partial = partial + p->half;
    sink(7);
    return (b | a) | (partial + 8);
}

API int less(node *p, int a, int b) {
    int old = next(a);
    int near_by = (p->half - (b + 1)) + (3 * old + p->value);
    change(&p->weight);
    if (step(old * near_by) < a - p->weight) sink(near_by);
    return old;
}

// The value before the step is still read after it, in the loop.
API void ahead(node *p, int *v, int c, int d) {
    for (int turn = 1; turn < d; turn += 2) {
        if (p->value > turn + turn) sink(5);
        for (int j = 1; j < 8; j++) {
            d = (turn + j) + (turn - next(turn));
            sink(1);
            v[(8 + c) & 15] = v[(c + d) & 15];
        }
    }
    sink(c);
}

// A register holds more than the byte of `low`.
API int bytes(node *p) {
    int whole = p->value;
    sink(1);
    unsigned char low = (unsigned char)whole;
    int more = next(low);
    p->value = more & whole;
    sink(2);
    return low + whole;
}

// The register of `chosen` has the address; the text adds `all` to a product
// where it reads it.
API int picked(node *all, int *v, int c, int d) {
    sink(7);
    node *chosen = &all[v[v[c & 15] & 15] & 3];
    int same = c;
    sink(1);
    last_node(all);
    if (-1 >= same * -1 + c) {
        do {
            if (chosen->value > d % 7) sink(d);
            else chosen = &all[v[d & 15] & 3];
            v[c & 15] = 100;
        } while (v[d & 15] != 3);
        if (v[c & 15] != 4) {
            chosen = chosen->link;
            last_node(chosen);
        }
    } else {
        sink(2);
        last_node(chosen);
    }
    sink(3);
    return same + c + same;
}

// The sum is `tot`; the address both of its terms are read at is nothing.
API int sum_of_two(int *v, __int64 i, __int64 j) {
    int tot = v[i + j] + v[i + j + 1];
    sink(tot);
    sink_long(i + j);
    return tot;
}

// Of the unrolled loop the record gives the register of the last `cur` to
// `best`, and that of the greatest value to `cur`.
API int greatest(int *v) {
    int best = v[0];
    int at = 0;
    for (int i = 1; i < 4; i++) {
        int cur = v[i];
        if (cur > best) {
            best = cur;
            at = i;
        }
    }
    sink(best);
    return at;
}

// Both arms start with a sum that is no variable; the record of `id` goes on
// into its register.
API int alike(node *p, int k) {
    int id = next(k);
    id &= 7;
    if (id != 3) {
        int one = p->value;
        sink(one + k);
        p->weight = one;
    } else {
        int two = p->value;
        sink(two + k);
        next(4);
        p->weight = two;
    }
    return k;
}

static __forceinline int mix(int a, int b) {
    unsigned h = a * 31u;
    h ^= h >> 3;
    h += b;
    h ^= h << 5;
    return (int)h;
}

// The record of `key` starts before the last step of its value.
API int mixed(int c, int d) {
    int key = 0;
    if (c > 3) {
        int idx = d & 15;
        sink(idx);
        key = mix(idx, idx);
    } else if (c == 1) {
        key = next(d);
    }
    sink(key);
    return key;
}

// The low half of `big` is another value than `big`.
API int halves(int a) {
    __int64 big = wide(a);
    int part = (int)big;
    sink(part);
    sink_long(big);
    return part;
}

// The register is that of `count` all the way, and the record says `old`.
API int stepped(int *v, int count) {
    for (int i = 0; i < 8; i++) {
        if (v[i] == count) count = v[i + 1];
        sink(count);
    }
    int old = count--;
    count = next(old);
    sink(old ^ count);
    return v[0];
}

// A sum that nothing reads before the loop is over.
API int counted(node *head) {
    int total = 0;
    for (node *at = head->link; at; at = at->link) total += at->value;
    sink(total);
    return total;
}

struct entry {
    int key;
    int count;
    int more[2];
};

struct table {
    int size;
    entry *all;
    unsigned __int64 bytes;
};

// The register the record calls `rest` has `half` first, which is added to.
API short adjusted(node *p, short by) {
    short rest = by;
    if (p) {
        if (p->half <= 0) rest += p->half;
        else if ((p->value & 0x80) == 0) rest -= 20;
    }
    return rest;
}

// The compiler adds `mid` where `at` is read: the register has `t->all`.
API int looked_up(table *t, int key) {
    int low = 0, high = t->size;
    while (low < high) {
        int mid = (low + high) >> 1;
        entry *at = t->all + mid;
        if (at->key == key) return at->count;
        if (at->key < key) low = mid + 1;
        else high = mid;
    }
    return 0;
}

// `at` is one further where it is read again: the text has `at[1]`.
API int next_one(node *p, int a) {
    node *at = p->link;
    sink(at->value);
    at++;
    sink(a);
    sink(at->value);
    return at->weight;
}

// The record calls the difference `cap`; `cap` itself is in another register.
API int room(node *p) {
    int used = p->value;
    int cap = p->weight;
    int free = cap - used;
    if (free < 0) free = 0;
    sink(free);
    sink(cap);
    sink(used);
    return free;
}

// The record calls `now - by` `old`.
API int health(node *p, int by) {
    int now = p->value;
    int old = now;
    now -= by;
    if (now < 0) now = 0;
    p->value = now;
    sink(old - now);
    sink(old);
    return now;
}

static __forceinline void report(bool on, int a) {
    if (on) sink(0);
    else sink(a);
}
static __forceinline int value_of(node *p) { return p->value; }

// The record calls what `report` passes on `left`.
API int spend(node *p) {
    int had = p->weight;
    p->weight = 5;
    report(false, had + 1);
    int left = value_of(p);
    sink(left);
    return left;
}

// `parts` is a structure the text has to define itself: its members are
// `field_0` and such, and `round` is the one local of the function.
struct parts;
struct open_parts { int state; int gap[7]; int flags; int more[5]; int kind; };
extern "C" APART parts *part(int a) { last = a; return (parts *)(__int64)last; }
static __forceinline bool busy(parts *of) {
    open_parts *in = (open_parts *)of;
    return in && in->state > 3 && (in->flags & 0x20) && in->kind == last;
}
API void polled() {
    for (int round = 1; round <= limit; round++)
        if (busy(part(round)))
            sink(round);
}

// Names of C++ that have the numbered names of the text in them.
namespace lib { namespace v2 {
APART int len(int a) { last = a; return last + 7; }
int total = 4;
struct Box { int a; APART int get(int n) { last = n; return last + a; } };
APART Box *box(int a) { static Box one; one.a = last = a; return &one; }
} }
namespace v1 { APART int size(int a) { last = a; return last + 9; } }
template <class T> struct Of { APART static int v1(int a) { last = a; return last * 5 + (int)sizeof(T); } };

API int versions(int c) {
    int width = next(c);
    int height = next(width);
    sink(lib::v2::len(height));
    sink(v1::size(width));
    sink(Of<lib::v2::Box>::v1(height));
    lib::v2::Box *box = lib::v2::box(width);
    sink(box->get(height) + lib::v2::total);
    sink(width);
    sink(height);
    return height;
}

// The record of `share` names a single of an XMM register.
API int shared(node *p) {
    int whole = next(p->value);
    float share = part_of(whole);
    int rest = next(whole + 1);
    sink_float(share);
    sink(rest);
    sink_float(share);
    sink(whole);
    return rest;
}

// Four floats live over the calls: two of them have XMM8 and XMM9.
API int four(node *p) {
    int whole = next(p->value);
    float one = part_of(whole);
    float two = part_of(whole + 1);
    float three = part_of(whole + 2);
    float four = part_of(whole + 3);
    int rest = next(whole + 4);
    sink_float(one);
    sink_float(two);
    sink_float(three);
    sink_float(four);
    sink(rest);
    sink_float(one * two + three * four);
    sink(whole);
    return rest;
}
