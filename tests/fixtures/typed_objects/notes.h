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

int check(Record *record);
void post(int line, Level level, double weight);

} // namespace shop
