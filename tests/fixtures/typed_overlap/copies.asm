; One body with two names, the second a label in it, as the run-time library
; has it. Copies from the end where the target is above the source.
PUBLIC memmove
_TEXT SEGMENT
memcpy PROC
memmove LABEL NEAR
        mov     rax, rcx
        cmp     rcx, rdx
        ja      down
        xor     r9d, r9d
up:     cmp     r9, r8
        je      done
        mov     r10b, [rdx + r9]
        mov     [rcx + r9], r10b
        inc     r9
        jmp     up
down:   test    r8, r8
        je      done
        dec     r8
        mov     r10b, [rdx + r8]
        mov     [rcx + r8], r10b
        jmp     down
done:   ret
memcpy ENDP
_TEXT ENDS
END
