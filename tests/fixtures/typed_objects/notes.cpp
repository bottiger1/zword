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

// A box, or a note in the same place, whose constructor is called.
EXPORT int draw(int width, int height, void *owner) {
    if (width > 0) {
        Box box;
        box.left = 2;
        box.top = 3;
        box.right = width;
        box.bottom = height;
        box.pen = 1;
        box.brush = 4;
        box.owner = owner;
        box.tag[0] = 0;
        width = area(box, 2);
    } else {
        Note(LEVEL_MID, "draw", 61) << "empty";
    }
    return width;
}

// One member of each union is given a value; the store of `length` and
// `height` has no other member's bytes.
EXPORT int pack(int rows) {
    Packet packet;
    packet.word = 0x12345678;
    packet.length = packet.height = 0;
    packet.cells[0].whole = 0;
    packet.cells[1].whole = 0x20001;
    packet.open = 0;
    packet.shut = 0;
    packet.last = rows;
    return send(&packet);
}

// A box again, given to a function that says no type, and a note there on the
// other way.
EXPORT int crate(int width, int height, void *owner) {
    if (width > 0) {
        Box box;
        box.left = 2;
        box.top = 3;
        box.right = width;
        box.bottom = height;
        box.pen = 1;
        box.brush = 4;
        box.owner = owner;
        box.tag[0] = 0;
        width = ship(&box);
    } else {
        Note(LEVEL_MID, "crate", 97) << "empty";
    }
    return width;
}

// The same place in turns: each round after the first, the box comes after
// the note's end.
EXPORT int turns(int rounds, void *owner) {
    int sum = 0;
    for (int round = 0; round < rounds; round++) {
        {
            Note note(LEVEL_LOW, "turns", round);
            note << "round";
        }
        {
            Box box;
            box.left = box.top = round;
            box.right = box.bottom = rounds;
            box.pen = box.brush = 1;
            box.owner = owner;
            box.tag[0] = 0;
            sum += ship(&box);
        }
    }
    return sum;
}

static inline const void *bytes_of(const Note &note) { return &note; }

// Between its constructor and its destructor a note is a note, whoever is
// given it.
EXPORT int lend(int rows) {
    return ship(bytes_of(Note(LEVEL_HIGH, "lend", rows))) + rows;
}

// Each member gets its value before the only call that takes the object, on
// each way: what the call is given is what was stored. (The objects here are
// those of functions that are inlined, and so not among the caller's variables.)
static __forceinline int spot_in(int kind, int far) {
    if (kind) {
        Spot spot;
        spot.y = 1.0f;
        spot.kind = kind;
        if (far) {
            spot.x = 8.0f;
            spot.count = 1;
            return find(spot);
        }
        spot.x = 0.5f;
        spot.count = 2;
        return find(spot) + 1;
    }
    return far;
}
EXPORT int spot(int kind, int far) { return spot_in(kind, far); }

// All members in one store.
static __forceinline int copy_in(const Spot *from) {
    if (from) {
        Spot spot = *from;
        return find(spot);
    }
    return 0;
}
EXPORT int copy(const Spot *from) { return copy_in(from); }

// One of them again after that: the first store does not come to the call as
// it is.
static __forceinline int change_in(const Spot *from, int count) {
    if (from) {
        Spot spot = *from;
        spot.count = count;
        return find(spot);
    }
    return count;
}
EXPORT int change(const Spot *from, int count) { return change_in(from, count); }

// On one way no call takes the object.
static __forceinline int perhaps_in(int kind, int count) {
    if (kind) {
        Spot spot;
        *(volatile int *)&spot.kind = kind;
        *(volatile int *)&spot.count = count;
        if (kind > count) {
            spot.x = spot.y = 2.0f;
            return find(spot);
        }
    }
    return count;
}
EXPORT int perhaps(int kind, int count) { return perhaps_in(kind, count); }

// Bytes of another object that no one reads, in the same place.
static __forceinline int spent_in(int kind) {
    if (kind) {
        volatile size gone[2];
        gone[0] = kind;
        gone[1] = 5;
    }
    {
        Spot spot;
        spot.x = spot.y = 2.0f;
        spot.kind = spot.count = kind;
        kind = find(spot);
    }
    return kind;
}
EXPORT int spent(int kind) { return spent_in(kind); }

// A loop between the store and the call.
static __forceinline int around_in(int rounds) {
    if (rounds) {
        Spot spot;
        spot.x = spot.y = 4.0f;
        spot.count = rounds;
        *(volatile int *)&spot.kind = rounds;
        while (rounds > 0) {
            rounds -= sink;
        }
        return find(spot);
    }
    return 1;
}
EXPORT int around(int rounds) { return around_in(rounds); }
