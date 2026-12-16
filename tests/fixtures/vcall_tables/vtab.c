/* Virtual calls whose table pointer the code leaves in a free argument
 * register, for tests/onecall.rs. The callers are naked so that each body
 * is exactly the shape the Microsoft compiler emits for the C++ in the
 * comment above it. None of the image is ever run. */
#include <stdint.h>

#define EXPORT __declspec(dllexport)
#define NAKED EXPORT __attribute__((naked))
#define ASM(body) __asm__(".intel_syntax noprefix\n" body ".att_syntax")

EXPORT void *vt_object;

/* `return vt_object->slot32(3, 7);`: the table pointer goes to r9, a
 * position past the three the call takes, for the jump. */
NAKED void vt_tail(void) {
    ASM("mov rcx, qword ptr [rip + vt_object]\n"
        "mov edx, 3\n"
        "mov r8d, 7\n"
        "mov r9, qword ptr [rcx]\n"
        "jmp qword ptr [r9 + 0x100]\n");
}

/* `o->slot3(); return 1;`: the table pointer in rdx. */
NAKED int32_t vt_call(void *o) {
    ASM("sub rsp, 0x28\n"
        "mov rdx, qword ptr [rcx]\n"
        "call qword ptr [rdx + 0x18]\n"
        "mov eax, 1\n"
        "add rsp, 0x28\n"
        "ret\n");
}

/* `s->ops->run(s, s->ops)`: a pointer read from a field of the first
 * argument, not its table pointer, is an argument as before. */
NAKED int32_t vt_field(void *s) {
    ASM("sub rsp, 0x28\n"
        "mov rdx, qword ptr [rcx + 8]\n"
        "call qword ptr [rdx + 0x10]\n"
        "mov eax, 2\n"
        "add rsp, 0x28\n"
        "ret\n");
}

/* `o->slot1(o->table, 5)` as the code reads it: the table pointer sits
 * before a position the function set, so it stays at its place. */
NAKED int32_t vt_before(void *o) {
    ASM("sub rsp, 0x28\n"
        "mov rdx, qword ptr [rcx]\n"
        "mov r8d, 5\n"
        "call qword ptr [rdx + 8]\n"
        "mov eax, 3\n"
        "add rsp, 0x28\n"
        "ret\n");
}

int entry(void) { return 0; }
