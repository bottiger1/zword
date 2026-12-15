# Review probes (Microsoft x64, hand-written): mv_ref and mv_ref3 are
# fixed f(a, b, c, d) spilled as MSVC /Od spills, passing &b; mv_over
# overwrites a slot first; mv_printf is the printf shape; mv_comp reads
# the slots through a computed index. c_* set RCX only.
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
