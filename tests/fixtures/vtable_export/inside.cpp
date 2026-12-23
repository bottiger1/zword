// A pointer in data to the second function of a table.
struct Typed {
    virtual int here();
    virtual int there();
    int number;
};
int Typed::here() { return number; }
int Typed::there() { return number + 1; }

extern "C" void *_ZTV5Typed[];
__attribute__((visibility("default"))) void **inside = &_ZTV5Typed[3];
