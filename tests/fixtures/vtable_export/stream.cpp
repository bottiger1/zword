// The tables for the time the stream is built, whose typeinfo is another
// library's: their destructors are never called, and the entries are zeros.
#include <iostream>
#include <sstream>

struct Pipe : std::iostream {
    std::stringbuf buffer;
    Pipe();
    virtual int kind();
    int number;
};
Pipe::Pipe() : std::iostream(&buffer) {}
int Pipe::kind() { return number; }

__attribute__((visibility("default"))) std::iostream *make_pipe() { return new Pipe; }
