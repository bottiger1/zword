// Objects on the stack that functions without debug information take. Nothing
// here is ever run.
#include "notes.h"

#define EXPORT extern "C" __declspec(dllexport)
using namespace shop;
extern volatile int sink;

// Objects without a variable: only the functions they are given to say what
// they are.
EXPORT int report(int rows, int columns) {
    if (rows != columns) {
        Note(LEVEL_HIGH, "report", 11) << "rows " << "differ";
    }
    if (rows > 9) {
        Note(LEVEL_MID, "report", 14).flush(15, LEVEL_HIGH);
    }
    return rows + sink;
}

// A note, or a shelf in the same place: it is neither.
EXPORT int either(int rows) {
    if (rows > 4) {
        Note(LEVEL_LOW, "either", 21) << "rows";
    } else {
        Shelf<int>(rows).put(3);
    }
    return rows + sink;
}

// 7 is no level, and a level after a number in a register of its own.
EXPORT int stray(int rows) {
    Note note((Level)7, "stray", 31);
    note << "stray";
    post(rows, LEVEL_HIGH, 0.5);
    return rows;
}

// Every member is given its zero, in wider stores than one each.
EXPORT int clear(int rows) {
    Record record;
    record.id = 0;
    record.weight = 0;
    record.open = record.sold = record.lent = record.lost = false;
    record.row = record.column = 0;
    record.name = 0;
    record.next = 0;
    record.level = LEVEL_LOW;
    record.tag = 0;
    record.count = rows;
    return check(&record);
}
