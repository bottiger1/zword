// One class for each thing that proves a vtable without a symbol, and one with none. Built by build.sh; see README.md.
#include "proofs.h"

// The destructor in its table stores its address before it calls `note`.
struct File {
    int handle;
    File(int h) : handle(h) {}
    virtual ~File() { note(this); }
    virtual int read() { return handle; }
};
// Two tables in one object.
struct Label {
    long long text;
    virtual long long length() { return text; }
};
struct Panel {
    long long width;
    virtual long long area() { return width; }
};
struct Button : Panel, Label {
    long long area() override { return width + 1; }
    long long length() override { return text + 2; }
};
// Abstract: GCC writes 0 for the destructors, which nothing can call, so the first slot is null.
struct Node {
    long long line;
    NOINLINE Node() : line(3) { note(this); }
    virtual ~Node() {}
    virtual int eval() = 0;
};
struct Sum : Node {
    int eval() override { return (int)line + 4; }
};
// Nothing here tells its constructor from code that stores the address of an array.
struct Plain {
    int value;
    Plain(int v) : value(v) {}
    virtual int get() { return value; }
};

API void make_file(int value) {
    File file(value);
    note(&file);
}
API void make_button(long long value) {
    Button button;
    button.width = value;
    button.text = value;
    note(&button);
}
API void make_sum() {
    Sum sum;
    note(&sum);
}
API void new_sum() { note(new Sum); }
API void make_plain(int value) {
    Plain plain(value);
    note(&plain);
}
