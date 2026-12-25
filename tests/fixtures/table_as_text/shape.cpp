// The address of a function in a table may read as text. The code starts at
// 0x180002000 here (/ALIGN:8192), so where the first word of Shape's table is
// 0x180002020 to 0x18000207f its bytes are a space or another character of
// ASCII, a space and a NUL.
#define API extern "C" __declspec(dllexport)
inline void *operator new(unsigned long long, void *at) noexcept { return at; }

struct Shape {
    virtual int area(int scale);
    virtual int edges();
    int width;
    const char *name;
    Shape(int w) : width(w), name("square") {}
};

int Shape::edges() { return 4; }

API void make(void *at, int width) { new (at) Shape(width); }

// Behind the rest of the code.
#pragma code_seg(".text$z")
int Shape::area(int scale) { return width * scale; }
