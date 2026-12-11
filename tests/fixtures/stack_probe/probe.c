/* Fixture for tests/onecall.rs: the Microsoft x64 stack probe and
 * stack-cookie check, linked statically as MSVC links them, and callers
 * that allocate a frame of a page or more through the probe. Built by
 * build.sh into probe.dll (x86-64 PE). */

/* The body of the runtime's __chkstk (chkstk.asm). */
__attribute__((naked, noinline)) void probe(void) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x10\n"
            "mov [rsp], r10\n"
            "mov [rsp + 8], r11\n"
            "xor r11, r11\n"
            "lea r10, [rsp + 0x18]\n"
            "sub r10, rax\n"
            "cmovb r10, r11\n"
            "mov r11, gs:[0x10]\n"
            "cmp r10, r11\n"
            "jae 2f\n"
            "and r10w, 0xf000\n"
            "1: lea r11, [r11 - 0x1000]\n"
            "mov byte ptr [r11], 0\n"
            "cmp r10, r11\n"
            "jne 1b\n"
            "2: mov r10, [rsp]\n"
            "mov r11, [rsp + 8]\n"
            "add rsp, 0x10\n"
            "ret\n"
            ".att_syntax\n");
}

/* The same body with R11 not restored: not the probe. */
__attribute__((naked, noinline)) void near_probe(void) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x10\n"
            "mov [rsp], r10\n"
            "mov [rsp + 8], r11\n"
            "xor r11, r11\n"
            "lea r10, [rsp + 0x18]\n"
            "sub r10, rax\n"
            "cmovb r10, r11\n"
            "mov r11, gs:[0x10]\n"
            "cmp r10, r11\n"
            "jae 2f\n"
            "and r10w, 0xf000\n"
            "1: lea r11, [r11 - 0x1000]\n"
            "mov byte ptr [r11], 0\n"
            "cmp r10, r11\n"
            "jne 1b\n"
            "2: mov r10, [rsp]\n"
            "mov rax, [rsp + 8]\n"
            "add rsp, 0x10\n"
            "ret\n"
            ".att_syntax\n");
}

__attribute__((noinline)) void report(void) { __builtin_trap(); }

unsigned long long cookie = 0x2b992ddfa232;

/* The body of the runtime's __security_check_cookie (amdsecgs.asm). */
__attribute__((naked, noinline)) void check(void) {
    __asm__(".intel_syntax noprefix\n"
            "cmp rcx, [rip + cookie]\n"
            "jne 2f\n"
            "rol rcx, 0x10\n"
            "test cx, 0xffff\n"
            "jne 1f\n"
            "ret\n"
            "1: ror rcx, 0x10\n"
            "2: jmp report\n"
            ".att_syntax\n");
}

__attribute__((noinline)) long long fill(char *p, long long n) {
    for (long long i = 0; i < n; i++) p[i] = (char)i;
    return p[n / 2];
}

/* __attribute__((ms_abi)) callers as MSVC emits them: the frame of 0x2028
 * bytes allocated through the probe, a cookie stored at its top and
 * checked before the return. */
long long big(long long n);
__asm__(".intel_syntax noprefix\n"
        ".text\n"
        ".globl big\n"
        "big:\n"
        "    push rbx\n"
        "    mov eax, 0x2030\n"
        "    call probe\n"
        "    sub rsp, rax\n"
        "    mov rax, [rip + cookie]\n"
        "    xor rax, rsp\n"
        "    mov [rsp + 0x2020], rax\n"
        "    mov rbx, rcx\n"
        "    mov rdx, rcx\n"
        "    lea rcx, [rsp + 0x20]\n"
        "    call fill\n"
        "    add rax, rbx\n"
        "    mov rcx, [rsp + 0x2020]\n"
        "    xor rcx, rsp\n"
        "    call check\n"
        "    add rsp, 0x2030\n"
        "    pop rbx\n"
        "    ret\n"
        ".att_syntax\n");

/* The same frame through the near miss: RAX after the call is unknown. */
long long big_near(long long n);
__asm__(".intel_syntax noprefix\n"
        ".text\n"
        ".globl big_near\n"
        "big_near:\n"
        "    push rbx\n"
        "    mov eax, 0x2030\n"
        "    call near_probe\n"
        "    sub rsp, rax\n"
        "    mov rbx, rcx\n"
        "    mov rdx, rcx\n"
        "    lea rcx, [rsp + 0x20]\n"
        "    call fill\n"
        "    add rax, rbx\n"
        "    add rsp, 0x2030\n"
        "    pop rbx\n"
        "    ret\n"
        ".att_syntax\n");

/* The same body comparing another global than the cookie the load
 * configuration names: not the runtime's check. */
unsigned long long other_cookie = 0x2b992ddfa232;
__attribute__((naked, noinline)) void check_other(void) {
    __asm__(".intel_syntax noprefix\n"
            "cmp rcx, [rip + other_cookie]\n"
            "jne 2f\n"
            "rol rcx, 0x10\n"
            "test cx, 0xffff\n"
            "jne 1f\n"
            "ret\n"
            "1: ror rcx, 0x10\n"
            "2: jmp report\n"
            ".att_syntax\n");
}

/* The load configuration directory: IMAGE_LOAD_CONFIG_DIRECTORY64 up to
 * its SecurityCookie field (offset 88), which names `cookie`. */
struct load_config {
    unsigned int size;
    unsigned char before[84];
    unsigned long long *security_cookie;
    unsigned char after[16];
};
__attribute__((used)) const struct load_config _load_config_used = {
    sizeof(struct load_config), {0}, &cookie, {0}};

int entry(void) {
    check_other();
    return (int)big(3) + (int)big_near(4);
}
