# Review probes (Microsoft x64, hand-written): mv_ref and mv_ref3 are
# fixed f(a, b, c, d) spilled as MSVC /Od spills, passing &b; mv_over
# overwrites a slot first; mv_printf is the printf shape; mv_comp reads
# the slots through a computed index. c_* set RCX only.
# Round 2: mv_two (&c and &d), mv_c (&c only), mv_b (&b, &c and &d);
# c_*_p set RCX (and RDX) only.
# Round 3: mv_pass hands &c on and passes R9 to g_r9, which reads it;
# c_pass_p sets RCX and RDX only.
# mv.S (self-written, Microsoft x64, built with zig cc -target x86_64-windows-gnu -shared).
.intel_syntax noprefix
.text
.macro FN name
.globl \name
\name:
.endm
# g_rd(p): reads *p.
FN g_rd
  mov rax, [rcx]
  ret
# g_rd3(p): reads p[0] + p[1] + p[2].
FN g_rd3
  mov rax, [rcx]
  add rax, [rcx+8]
  add rax, [rcx+16]
  ret
# (A) non-variadic f(a, b, c, d) as an /Od build spills it, passing &b: g reads b through the pointer.
FN mv_ref
  mov [rsp+0x10], rdx
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  sub rsp, 0x28
  lea rcx, [rsp+0x38]
  call g_rd
  add rsp, 0x28
  ret
# (A2) the same, g reads b, c and d (a struct built in the home space).
FN mv_ref3
  mov [rsp+0x10], rdx
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  sub rsp, 0x28
  lea rcx, [rsp+0x38]
  call g_rd3
  add rsp, 0x28
  ret
# (B) variadic shape, but reads the first variadic slot through a computed offset (rsp + 8*k) before va_start.
FN mv_comp
  mov [rsp+0x10], rdx
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  lea rax, [rsp+0x10]
  mov r10, rcx
  and r10, 1
  mov rax, [rax + r10*8]
  ret
# (C) a slot overwritten after the spill, before the address escapes.
FN mv_over
  mov [rsp+0x10], rdx
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  mov qword ptr [rsp+0x18], 0
  sub rsp, 0x28
  lea rcx, [rsp+0x38]
  call g_rd3
  add rsp, 0x28
  ret
# (D) printf-like control: spills, va pointer to g_rd, format read.
FN mv_printf
  mov [rsp+0x10], rdx
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  mov rax, [rcx]
  sub rsp, 0x28
  lea rcx, [rsp+0x38]
  call g_rd
  add rsp, 0x28
  ret
.macro CALLER name callee
FN \name
  sub rsp, 0x28
  mov ecx, 1
  call \callee
  add rsp, 0x28
  ret
.endm
CALLER c_ref mv_ref
CALLER c_ref3 mv_ref3
CALLER c_comp mv_comp
CALLER c_over mv_over
CALLER c_printf mv_printf
# (E) fixed f(a, b, c, d) { return g2(&c, &d) + b; } as an optimising build homes c and d: &c (R8's slot) and &d
# escape, b is read from RDX. g2 reads both.
FN g_two
  mov rax, [rcx]
  add rax, [rdx]
  ret
FN mv_two
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  push rbx
  sub rsp, 0x20
  mov rbx, rdx
  lea rcx, [rsp+0x40]
  lea rdx, [rsp+0x48]
  call g_two
  add rax, rbx
  add rsp, 0x20
  pop rbx
  ret
FN c_two
  sub rsp, 0x28
  mov ecx, 1
  mov edx, 2
  mov r8d, 3
  mov r9d, 4
  call mv_two
  add rsp, 0x28
  ret
# (F) the same with only &c passed; g3 reads c and the word above it (d).
FN mv_c
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  push rbx
  sub rsp, 0x20
  mov rbx, rdx
  lea rcx, [rsp+0x40]
  call g_rd3
  add rax, rbx
  add rsp, 0x20
  pop rbx
  ret
FN c_c
  sub rsp, 0x28
  mov ecx, 1
  mov edx, 2
  mov r8d, 3
  mov r9d, 4
  call mv_c
  add rsp, 0x28
  ret
# Callers of mv_two / mv_c that set RCX and RDX only and leave R8, R9 as received.
FN c_two_p
  sub rsp, 0x28
  mov ecx, 1
  mov edx, 2
  call mv_two
  add rsp, 0x28
  ret
FN c_c_p
  sub rsp, 0x28
  mov ecx, 1
  mov edx, 2
  call mv_c
  add rsp, 0x28
  ret
# (G) fixed f(a, b, c, d) { return g3(&b, &c, &d) + a; }: b, c, d homed, three addresses escape, a read from RCX.
FN g_three
  mov rax, [rcx]
  add rax, [rdx]
  add rax, [r8]
  ret
FN mv_b
  mov [rsp+0x10], rdx
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  push rbx
  sub rsp, 0x20
  mov rbx, rcx
  lea rcx, [rsp+0x38]
  lea rdx, [rsp+0x40]
  lea r8, [rsp+0x48]
  call g_three
  add rax, rbx
  add rsp, 0x20
  pop rbx
  ret
FN c_b_p
  sub rsp, 0x28
  mov ecx, 1
  call mv_b
  add rsp, 0x28
  ret
# (H) mv1 round 4: R9 spilled and passed through, unchanged, to a callee that reads R9; &c is the one escape.
FN g_r9
  mov rax, [rcx]
  add rax, r9
  ret
FN mv_pass
  mov [rsp+0x18], r8
  mov [rsp+0x20], r9
  push rbx
  sub rsp, 0x20
  mov rbx, rdx
  lea rcx, [rsp+0x40]
  call g_r9
  add rax, rbx
  add rsp, 0x20
  pop rbx
  ret
FN c_pass_p
  sub rsp, 0x28
  mov ecx, 1
  mov edx, 2
  call mv_pass
  add rsp, 0x28
  ret
