// The functions `notes.cpp` calls. Built without debug information: the PDB
// has their decorated names and nothing else of them.
#include "notes.h"

volatile int sink;
extern "C" int _fltused = 0;

namespace shop {

Note::Note(Level level, const char *file, int line)
    : level(level), file(file), line(line), used(0) {
    text[0] = 0;
}
Note::~Note() { sink = used; }
Note &Note::operator<<(const char *add) {
    while (*add && used < 23) text[used++] = *add++;
    text[used] = 0;
    return *this;
}
void Note::flush(int line, Level level) const { sink = line * level + used; }

int send(const Packet *packet) {
    sink = packet->length + packet->height + packet->cells[1].whole + packet->shut + packet->last;
    return packet->word;
}
int check(Record *record) {
    sink = record->count + record->id;
    return record->open + record->row + (record->next != 0);
}
void post(int line, Level level, double weight) { sink = line + level + (int)weight; }

} // namespace shop
