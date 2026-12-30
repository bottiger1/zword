// The order of plain loads beside an instruction other threads see.
struct job {
    int first;
    int state;
    int count;
    int last;
};

// The state is read before the member it guards, and the count is locked.
int asked(struct job *j) {
    __atomic_fetch_add(&j->count, 1, __ATOMIC_SEQ_CST);
    int state = __atomic_load_n(&j->state, __ATOMIC_ACQUIRE);
    int value = j->first;
    if (state == 2)
        return value * 7 + j->last;
    return value - 3;
}

// The same without a locked instruction.
int plain(struct job *j) {
    int state = __atomic_load_n(&j->state, __ATOMIC_ACQUIRE);
    int value = j->first;
    if (state == 2)
        return value * 7 + j->last;
    return value - 3;
}

// Waits for another thread, then reads.
int waited(struct job *j) {
    while (__atomic_load_n(&j->count, __ATOMIC_ACQUIRE) == 0)
        ;
    int state = __atomic_load_n(&j->state, __ATOMIC_ACQUIRE);
    int value = j->first;
    if (state == 2)
        return value * 7 + j->last;
    return value - 3;
}

// One load alone beside a locked instruction.
int counted(struct job *j) {
    __atomic_fetch_add(&j->count, 1, __ATOMIC_SEQ_CST);
    return j->first;
}
