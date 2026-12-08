[org 0x7C00]
[bits 16]

; KosmOS v9.2.5 NASM BIOS stage-1 boot sector
; Loads boot/stage2.asm from disk, then jumps to it.
;
; This file MUST stay exactly 512 bytes after assembly.
; The installer compiles it with:
;   -DSTAGE2_LBA=<where stage2 was appended>
;   -DSTAGE2_SECTORS=<stage2 size in sectors>

%ifndef STAGE2_LBA
%define STAGE2_LBA 1
%endif

%ifndef STAGE2_SECTORS
%define STAGE2_SECTORS 1
%endif

STAGE2_LOAD_SEG equ 0x0000
STAGE2_LOAD_OFF equ 0x8000

start:
    cli
    cld
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7C00
    sti

    mov [boot_drive], dl
    mov ah, 0x41
    mov bx, 0x55AA
    mov dl, [boot_drive]
    int 0x13
    jc boot_error
    cmp bx, 0xAA55
    jne boot_error
    test cx, 0x0001
    jz boot_error

    mov si, dap_stage2
    mov dl, [boot_drive]
    mov ah, 0x42
    int 0x13
    jc boot_error

    mov dl, [boot_drive]
    jmp STAGE2_LOAD_SEG:STAGE2_LOAD_OFF

boot_error:
    mov si, error_msg
.print:
    lodsb
    test al, al
    jz .halt
    mov ah, 0x0E
    mov bh, 0
    mov bl, 0x0C
    int 0x10
    jmp .print
.halt:
    xor ah, ah
    int 0x16
    int 0x19
    jmp $

boot_drive db 0

dap_stage2:
    db 0x10, 0x00
    dw STAGE2_SECTORS
    dw STAGE2_LOAD_OFF
    dw STAGE2_LOAD_SEG
    dq STAGE2_LBA

error_msg db 'KosmOS boot error. Press any key.', 13, 10, 0

; Install metadata is patched by xtask at bytes 416..423. Never execute it.
; The old MBR marker and version live at 432..445.
times 416-($-$$) db 0
db 'K64B'                 ; 416..419: signed boot payload length field
dd 0                      ; 420..423: sector count, patched by xtask
db 'FBV9' ; 424..427: component-only FileBoot, KosmFS V9
dd 0 ; 428..431: FBP1 / FBO1 only on sparse installed BIOS disks
times 432-($-$$) db 0
times 510-($-$$) db 0
dw 0xAA55
