// Literals of one character or none, and what has the address of one without
// being meant as it. The linker puts them in the order of the object file, each
// at a multiple of 4 or, the empty one, at any byte.
typedef unsigned long long u64;
#define OUT extern "C" __declspec(dllexport)
#define APART __declspec(noinline)

static volatile int sink;

struct Label {
    const char *name;
    const char *other;
    int id;
};

APART int put(const char *text, int number) {
    int sum = number;
    while (*text) sum = sum * 31 + *text++;
    sink = sum;
    return sum;
}
APART int counted(const char *text, int count) {
    int sum = 0;
    for (int i = 0; i < count; i++) sum = sum * 33 + text[i];
    sink = sum;
    return sum;
}
APART int between(const char *from, const char *to) {
    int sum = 0;
    while (from != to) sum = sum * 37 + *from++;
    sink = sum;
    return sum;
}
APART int back(const char *end) {
    int sum = 0;
    for (int i = 1; i < 6; i++) sum = sum * 41 + end[-i];
    sink = sum;
    return sum;
}
APART int bytes(const unsigned char *data) {
    sink = data[0];
    return data[0];
}
APART int wide(const wchar_t *text) {
    sink = text[0];
    return text[0];
}
APART int any(const void *data) {
    sink = *(const char *)data;
    return sink;
}
APART const char *same(const char *text) {
    sink = *text;
    return text;
}
APART const char *name_of(const Label *label) {
    sink = label->id;
    return label->name;
}

// Six bytes: what comes next stands apart from it.
OUT int first(int n) { return put("first", n); }
OUT int one_character(int n) { return put("0", n) + 1; }
OUT int counted_two(int n) { return counted("G", 2) + n; }
OUT int escapes(int n) {
    return put("\"", n) + put("\\", n) + put("\n", n) + put("%", n) + put("?", n) + put("'", n);
}
OUT int in_place_of_null(const Label *label, int n) {
    const char *name = name_of(label);
    return put(name ? name : "-", n) + 1;
}
OUT const char *given_back(const Label *label) {
    const char *name = name_of(label);
    return name ? name : "+";
}
OUT int chosen(int n) { return put(n > 3 ? "a" : "b", n) + 1; }
OUT int twice(int n) { return put("t", n) + put("t", n + 1); }

// Not characters of `char`, or more than one character.
OUT int control(int n) { return put("\x01", n) + 1; }
OUT int not_text(int n) { return put("\xe9", n) + 1; }
OUT int wide_one(int n) { return wide(L"w") + n; }
OUT int wide_none(int n) { return wide(L"") + n; }
OUT int goes_on(int n) { return counted("k\0l", 3) + n; }
OUT int only_nul(int n) { return counted("\0", 2) + n; }
OUT int unsigned_bytes(int n) { return bytes((const unsigned char *)"u") + n; }
OUT int as_data(int n) { return any("v") + n; }

// The address is a value: every use of it is one.
OUT int compared(Label *label, int n) {
    label->name = "6";
    const char *text = same("6");
    return text == label->name ? n : 2;
}
OUT int compared_here(const char *name, int n) {
    if (name == "8") return n;
    return put("8", n);
}

// Eight bytes: the literal behind them stands where they end.
OUT int literal_and_end(int n) { return between("seven c", "seven c" + 8) + n; }
OUT int behind_it(int n) { return put("7", n) + 1; }
OUT int literal_end(int n) { return back("lastone" + sizeof "lastone") + n; }
OUT int behind_that(int n) { return put("3", n) + 1; }

// Numbers that look like text, and an array something writes.
static const int numbers[4] = {0x30, 0x31, 0x32, 0x33};
OUT int number(int n) { return put((const char *)&numbers[1], n) + 1; }
static char written[2] = "9";
OUT int changed(int n) {
    written[0] = (char)n;
    return put(written, n) + 1;
}
// The end of an array that a literal stands behind.
static const char letters[4] = {'a', 'b', 'c', 'd'};
OUT int array_end(int n) { return between(letters, letters + 4) + n; }
OUT int behind_array(int n) { return put("5", n) + 1; }

// The empty literal is only here: it stands right behind the one before it.
OUT int null_is_empty(const Label *label, int n) {
    const char *name = name_of(label);
    return put(name ? name : "", n) + 1;
}
// A null pointer means the end of the literal.
OUT int null_is_the_end(const Label *label, int n) {
    const char *text = "eight c", *end = name_of(label);
    return between(text, end ? end : text + 8) + n;
}
OUT int behind_eight(int n) { return put("e", n) + 1; }
// The end of an array of the same bytes as the literal.
static const char eight[4] = {'8', '8', '8', '8'};
OUT int null_is_array_end(const Label *label, int n) {
    const char *end = name_of(label);
    return between(eight, end ? end : eight + 4) + n;
}
