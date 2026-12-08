[org 0x8000]
[bits 16]

; KosmOS v7 experimental BIOS stage2: no bootloader-api handoff.
; Shows UEFI-style logo mask in VGA mode 13h, loads a flat stage3 payload,
; switches to protected mode, then jumps directly to 0x10000.

%ifndef KERNEL_LBA
%define KERNEL_LBA 64
%endif

%ifndef KERNEL_SECTORS
%define KERNEL_SECTORS 8
%endif

start:
    cli
    cld
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7000
    sti
    mov [boot_drive], dl

    ; VGA 320x200x256, used only for BIOS experimental splash.
    mov ax, 0x0013
    int 0x10
    call set_palette
    call clear_graphics
    call draw_logo_mask
    call draw_progress

    call load_stage3
    jc disk_error

    call enable_a20
    cli
    lgdt [gdt_descriptor]
    mov eax, cr0
    or eax, 1
    mov cr0, eax
    jmp 0x08:protected_mode

set_palette:
    ; palette index 1 = deep blue background
    mov dx, 0x03C8
    mov al, 1
    out dx, al
    inc dx
    mov al, 2
    out dx, al
    mov al, 6
    out dx, al
    mov al, 18
    out dx, al

    ; index 15 = bright logo white-blue
    mov dx, 0x03C8
    mov al, 15
    out dx, al
    inc dx
    mov al, 52
    out dx, al
    mov al, 58
    out dx, al
    mov al, 63
    out dx, al

    ; index 31 = cyan accent
    mov dx, 0x03C8
    mov al, 31
    out dx, al
    inc dx
    mov al, 10
    out dx, al
    mov al, 42
    out dx, al
    mov al, 63
    out dx, al
    ret

clear_graphics:
    mov ax, 0xA000
    mov es, ax
    xor di, di
    mov ax, 0x0101
    mov cx, 32000
    rep stosw
    ret

draw_logo_mask:
    ; Same mask source as the UEFI logo, centered for 320x200 BIOS VGA.
    push ds
    xor ax, ax
    mov ds, ax
    mov ax, 0xA000
    mov es, ax
    mov si, logo_mask
    mov di, (24 * 320) + ((320 - LOGO_WIDTH) / 2)
    mov bx, LOGO_HEIGHT
.row:
    mov cx, LOGO_WIDTH
.col:
    lodsb
    test al, al
    jz .skip
    mov byte [es:di], 15
.skip:
    inc di
    loop .col
    add di, 320 - LOGO_WIDTH
    dec bx
    jnz .row
    pop ds
    ret

draw_progress:
    mov ax, 0xA000
    mov es, ax
    ; progress frame
    mov di, (164 * 320) + 60
    mov cx, 200
.frame_top:
    mov byte [es:di], 31
    inc di
    loop .frame_top
    mov di, (176 * 320) + 60
    mov cx, 200
.frame_bottom:
    mov byte [es:di], 31
    inc di
    loop .frame_bottom
    ; filled bar
    mov bx, 0
.bar_y:
    mov di, ((167 * 320) + 64)
    mov ax, bx
    mov dx, 320
    mul dx
    add di, ax
    mov cx, 192
.bar_x:
    mov byte [es:di], 15
    inc di
    loop .bar_x
    inc bx
    cmp bx, 7
    jb .bar_y
    ret

load_stage3:
    mov word [dap_kernel_count], KERNEL_SECTORS
    mov dword [dap_kernel_lba], KERNEL_LBA
    mov dword [dap_kernel_lba + 4], 0
    mov si, dap_kernel
    mov dl, [boot_drive]
    mov ah, 0x42
    int 0x13
    ret

disk_error:
    mov ax, 0x0003
    int 0x10
    mov si, disk_error_msg
    call print
    xor ah, ah
    int 0x16
    int 0x19
    jmp $

print:
    lodsb
    test al, al
    jz .done
    mov ah, 0x0E
    mov bh, 0
    mov bl, 0x0F
    int 0x10
    jmp print
.done:
    ret

enable_a20:
    in al, 0x92
    or al, 00000010b
    out 0x92, al
    ret

boot_drive db 0

dap_kernel:
    db 0x10, 0x00
dap_kernel_count:
    dw 0
    dw 0x0000
    dw 0x1000
dap_kernel_lba:
    dq 0

GDT_START:
    dq 0
    dq 0x00CF9A000000FFFF
    dq 0x00CF92000000FFFF
GDT_END:

gdt_descriptor:
    dw GDT_END - GDT_START - 1
    dd GDT_START

disk_error_msg db 'KosmOS BIOS no-api disk read error. Press key.', 13, 10, 0

[bits 32]
protected_mode:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax
    mov ss, ax
    mov esp, 0x90000
    mov al, 0xFF
    out 0x21, al
    out 0xA1, al
    jmp 0x08:0x00010000

[bits 16]
%include "boot/logo_pixels.inc"
