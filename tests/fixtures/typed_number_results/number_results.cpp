// Values that are pointers to numbers by what the function called returns, and
// such values in place of a null: see README.md. Synthetic names only.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define HIDDEN
#define KEPT extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#define HIDDEN __attribute__((visibility("hidden")))
#define KEPT extern "C" __attribute__((visibility("hidden"), noipa))
#endif

typedef unsigned char octet;

struct Tag {
    const char *label;
    int *marks;
    float *rates;
    unsigned long long number;
    int uses;
    octet *octets;
};
struct Source {
    virtual const char *Label(int which);
    virtual int *Marks();
    int uses;
};

struct Sink {
    virtual void Rename(const char *name, int which);
    int uses;
};

HIDDEN volatile int g_used;
HIDDEN unsigned long long g_total;
HIDDEN int g_marks[4] = {5, 6, 7, 8};

KEPT const char *label_of(Tag *t) { g_used++; return t->label; }
KEPT int *marks_of(Tag *t) { g_used++; return t->marks; }
KEPT float *rates_of(Tag *t) { g_used++; return t->rates; }
KEPT unsigned long long number_of(Tag *t) { g_used++; return t->number; }
KEPT octet *octets_of(Tag *t) { g_used++; return t->octets; }
KEPT void show(const char *text, int size) { g_used += size; g_total += (unsigned long long)text; }
KEPT void log_marks(int *marks, int size) { g_used -= size; g_total += (unsigned long long)marks; }

// The other arm is a constant's address.
API void show_label(Tag *t) {
    const char *label = label_of(t);
    show(label ? label : "none", 1);
    g_used = 3;
}
API void show_member(Tag *t) {
    const char *label = t->label;
    show(label ? label : "none", 2);
    g_used = 4;
}
API const char *label_or_none(Tag *t) {
    const char *label = label_of(t);
    return label ? label : "none";
}
API void log_or_default(Tag *t) {
    int *marks = marks_of(t);
    log_marks(marks ? marks : g_marks, 4);
    g_used = 5;
}
// The conditional is kept in a variable.
API void show_twice(Tag *t) {
    const char *label = t->label ? t->label : "none";
    show(label, 1);
    show(label, 2);
    g_used = 8;
}
API void rename_sink(Sink *s, Tag *t) {
    const char *label = t->label;
    s->Rename(label ? label : "none", 2);
    g_used = 7;
}
// Read as what it points to.
API int third_mark(Tag *t) {
    int *marks = marks_of(t);
    return marks ? marks[2] + marks[t->uses] : 0;
}
API float second_rate(Tag *t) {
    float *rates = rates_of(t);
    return rates ? rates[1] * rates[3] : 0.0f;
}
API int first_letter(Source *s, int which) {
    const char *label = s->Label(which);
    return label ? label[0] + label[2] : -1;
}
API void set_marks(Source *s, int mark) {
    int *marks = s->Marks();
    marks[0] = mark;
    marks[3] = mark + 1;
}

// A number is added to what the conditional gives: in C `int *` would step
// by 4 bytes.
API void add_to_choice(Tag *t, int n) {
    int *marks = marks_of(t);
    g_total = (unsigned long long)(marks ? marks : g_marks) + n;
}
// Two types.
API unsigned long long either(Tag *t, int n) {
    unsigned long long value = n > 3 ? (unsigned long long)marks_of(t) : (unsigned long long)label_of(t);
    g_total = value * 3;
    g_used = 6;
    return value;
}
// A number.
API unsigned long long plain_number(Tag *t) {
    unsigned long long value = number_of(t);
    g_total = value;
    return value ? value : 9;
}
const char *Source::Label(int which) { return which ? "one" : 0; }
int *Source::Marks() { return g_marks; }
void Sink::Rename(const char *name, int which) { uses += which; show(name, which); }
Source g_source;
Sink g_sink;
// The product wraps in the code; the type is a typedef's.
API void scale_octet(Tag *t, int by) {
    octet *octets = octets_of(t);
    g_marks[1] = *octets * by;
}
