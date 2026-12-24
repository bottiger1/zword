// What `notes.cpp`, built with debug information, and `notes_lib.cpp`, built
// without, both see.
#pragma once

typedef unsigned long long size;

namespace shop {

enum Level { LEVEL_LOW = 0, LEVEL_MID = 1, LEVEL_HIGH = 3 };

struct Note {
    Note(Level level, const char *file, int line);
    ~Note();
    Note &operator<<(const char *text);
    void flush(int line, Level level) const;

    Level level;
    const char *file;
    int line;
    int used;
    char text[24];
};

// The same size, other members.
template <class T> struct Shelf {
    Shelf(int rows);
    ~Shelf();
    void put(T value);

    T first;
    T second;
    T *more;
    int rows;
    int columns;
    T last[6];
};

// Members of many kinds, each cleared.
struct Record {
    int id;
    float weight;
    bool open, sold, lent, lost;
    short row, column;
    const char *name;
    Record *next;
    Level level;
    char tag;
    int count;
};

// No constructor, and no member where a `Note` has the same one.
struct Box {
    int left, top, right, bottom;
    short pen, brush;
    void *owner;
    char tag[8];
};

struct Colour {
    unsigned char red, green, blue, alpha;
};

// Bytes with more than one member: a union without a name, one in an array,
// and one inside a structure of another; and bits.
struct Packet {
    union {
        unsigned char kind;
        unsigned word;
        Colour colour;
    };
    int length, height;
    union Cell {
        struct {
            short low, high;
        } half;
        int whole;
    } cells[2];
    unsigned open : 3, shut : 29;
    int last;
};

// No constructor.
struct Spot {
    float x, y;
    int kind, count;
};

// A function whose name says nothing of what it takes.
extern "C" int ship(const void *bytes);

int area(const Box &box, int scale);
int send(const Packet *packet);
int check(Record *record);
int find(const Spot &spot);
void post(int line, Level level, double weight);

} // namespace shop
