; KosmOS Custom ASM UEFI Bootloader
; Experimental pure NASM x86_64 UEFI application.
;
; Build with:
;   nasm -f win64 uefi_asm_boot\bootx64.asm -o uefi_asm_boot\bootx64.obj
;   lld-link /subsystem:efi_application /entry:efi_main /out:BOOTX64.EFI uefi_asm_boot\bootx64.obj
;
; This is intentionally separate from the stable Rust UEFI loader. It is a real
; EFI application entry in assembly. The KosmOS logo mask is generated from the
; Rust logo pipeline into logo_pixels.inc, then included here.
;
; UEFI x64 ABI:
;   RCX = ImageHandle
;   RDX = EFI_SYSTEM_TABLE*
;   Microsoft x64 calling convention, 32-byte shadow space for calls.

BITS 64
default rel

%include "logo_pixels.inc"

EFI_SUCCESS equ 0

; EFI_SYSTEM_TABLE offsets on x86_64
ST_CON_OUT       equ 0x40
ST_BOOT_SERVICES equ 0x60

; EFI_SIMPLE_TEXT_OUTPUT_PROTOCOL offsets
CONOUT_OUTPUT_STRING equ 0x08

; EFI_BOOT_SERVICES offsets
BS_LOCATE_PROTOCOL equ 0x140
BS_STALL           equ 0x0F8

; EFI_GRAPHICS_OUTPUT_PROTOCOL offsets
GOP_MODE equ 0x18

; EFI_GRAPHICS_OUTPUT_PROTOCOL_MODE offsets
GOPM_INFO              equ 0x08
GOPM_FRAMEBUFFER_BASE  equ 0x18
GOPM_FRAMEBUFFER_SIZE  equ 0x20

; EFI_GRAPHICS_OUTPUT_MODE_INFORMATION offsets
GOPI_HORIZONTAL_RESOLUTION equ 0x04
GOPI_VERTICAL_RESOLUTION   equ 0x08
GOPI_PIXEL_FORMAT          equ 0x0C
GOPI_PIXELS_PER_SCANLINE   equ 0x20

section .text
global efi_main

efi_main:
    sub rsp, 0x48
    mov [image_handle], rcx
    mov [system_table], rdx

    mov rax, [rdx + ST_CON_OUT]
    mov [con_out], rax
    mov rax, [rdx + ST_BOOT_SERVICES]
    mov [boot_services], rax

    ; No upper console title: the graphical boot panel carries the visual identity.

    call init_gop
    test rax, rax
    jnz .text_only

    call draw_bootscreen
    lea rdx, [msg_fb_ok]
    call print_utf16
    lea rdx, [msg_gop_ok]
    call print_utf16
    lea rdx, [msg_logo_ok]
    call print_utf16
    jmp .done_screen

.text_only:
    lea rdx, [msg_gop_fail]
    call print_utf16

.done_screen:
    ; Stall a little so the custom ASM screen is visible.
    mov rcx, 900000
    call stall_us

    lea rdx, [msg_chainload_todo]
    call print_utf16

.hang:
    hlt
    jmp .hang

    ; If this loader should return to firmware instead of hanging:
    ; xor rax, rax
    ; add rsp, 0x48
    ; ret

; print_utf16(RDX = CHAR16*)
print_utf16:
    sub rsp, 0x28
    mov rax, [con_out]
    test rax, rax
    jz .out
    mov r8, [rax + CONOUT_OUTPUT_STRING]
    mov rcx, rax
    call r8
.out:
    add rsp, 0x28
    ret

; stall_us(RCX = microseconds)
stall_us:
    sub rsp, 0x28
    mov rax, [boot_services]
    test rax, rax
    jz .out
    mov rax, [rax + BS_STALL]
    call rax
.out:
    add rsp, 0x28
    ret

init_gop:
    ; LocateProtocol(&GraphicsOutputProtocolGuid, NULL, &gop_ptr)
    sub rsp, 0x38
    mov rax, [boot_services]
    test rax, rax
    jz .fail
    mov rax, [rax + BS_LOCATE_PROTOCOL]
    lea rcx, [gop_guid]
    xor rdx, rdx
    lea r8, [gop_ptr]
    call rax
    test rax, rax
    jnz .fail

    mov rax, [gop_ptr]
    test rax, rax
    jz .fail
    mov rbx, [rax + GOP_MODE]
    test rbx, rbx
    jz .fail
    mov rcx, [rbx + GOPM_INFO]
    test rcx, rcx
    jz .fail
    mov eax, [rcx + GOPI_HORIZONTAL_RESOLUTION]
    mov [screen_w], eax
    mov eax, [rcx + GOPI_VERTICAL_RESOLUTION]
    mov [screen_h], eax
    mov eax, [rcx + GOPI_PIXELS_PER_SCANLINE]
    mov [stride_px], eax
    mov rax, [rbx + GOPM_FRAMEBUFFER_BASE]
    mov [fb_base], rax
    xor rax, rax
    add rsp, 0x38
    ret
.fail:
    mov rax, 1
    add rsp, 0x38
    ret

draw_bootscreen:
    push rbx
    push r12
    push r13
    push r14
    push r15

    call fill_background
    call draw_logo_shadow
    call draw_logo
    call draw_progress_bar

    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

; Writes one BGRA pixel. Most QEMU/OVMF modes use BGRA. The Rust loader still
; remains available for full PixelFormat-aware drawing.
; ECX=x, EDX=y, R8D=color_bgra
put_pixel:
    mov eax, [screen_w]
    cmp ecx, eax
    jae .out
    mov eax, [screen_h]
    cmp edx, eax
    jae .out
    mov eax, edx
    imul eax, [stride_px]
    add eax, ecx
    shl rax, 2
    add rax, [fb_base]
    mov [rax], r8d
.out:
    ret

fill_background:
    xor edx, edx
.y:
    mov eax, [screen_h]
    cmp edx, eax
    jae .done
    xor ecx, ecx
.x:
    mov eax, [screen_w]
    cmp ecx, eax
    jae .next_y
    ; simple blue vertical banding
    mov r8d, 0x00361f08      ; dark blue BGRA-ish
    test edx, 0x20
    jz .p
    mov r8d, 0x004a2b0c
.p:
    call put_pixel
    inc ecx
    jmp .x
.next_y:
    inc edx
    jmp .y
.done:
    ret

draw_logo_shadow:
    mov eax, [screen_w]
    sub eax, LOGO_WIDTH
    shr eax, 1
    add eax, 8
    mov [logo_x], eax
    mov eax, [screen_h]
    sub eax, LOGO_HEIGHT
    shr eax, 1
    sub eax, 14
    add eax, 8
    mov [logo_y], eax

    xor r13d, r13d
.sy:
    cmp r13d, LOGO_HEIGHT
    jae .done
    xor r12d, r12d
.sx:
    cmp r12d, LOGO_WIDTH
    jae .next
    mov eax, r13d
    imul eax, LOGO_WIDTH
    add eax, r12d
    movzx eax, byte [logo_mask + rax]
    test eax, eax
    jz .skip
    mov ecx, [logo_x]
    add ecx, r12d
    mov edx, [logo_y]
    add edx, r13d
    mov r8d, 0x00150a03
    call put_pixel
.skip:
    inc r12d
    jmp .sx
.next:
    inc r13d
    jmp .sy
.done:
    ret

draw_logo:
    mov eax, [screen_w]
    sub eax, LOGO_WIDTH
    shr eax, 1
    mov [logo_x], eax
    mov eax, [screen_h]
    sub eax, LOGO_HEIGHT
    shr eax, 1
    sub eax, 14
    mov [logo_y], eax

    xor r13d, r13d
.ly:
    cmp r13d, LOGO_HEIGHT
    jae .done
    xor r12d, r12d
.lx:
    cmp r12d, LOGO_WIDTH
    jae .next
    mov eax, r13d
    imul eax, LOGO_WIDTH
    add eax, r12d
    movzx eax, byte [logo_mask + rax]
    test eax, eax
    jz .skip
    mov ecx, [logo_x]
    add ecx, r12d
    mov edx, [logo_y]
    add edx, r13d
    ; KosmOS blue/cyan logo color
    mov r8d, 0x00ffe27a
    cmp al, 128
    jb .dim
    mov r8d, 0x00fff4b8
.dim:
    call put_pixel
.skip:
    inc r12d
    jmp .lx
.next:
    inc r13d
    jmp .ly
.done:
    ret

draw_progress_bar:
    mov eax, [screen_w]
    sub eax, 420
    shr eax, 1
    mov [bar_x], eax
    mov eax, [screen_h]
    shr eax, 1
    add eax, 130
    mov [bar_y], eax

    xor edx, edx
.py:
    cmp edx, 16
    jae .done
    xor ecx, ecx
.px:
    cmp ecx, 420
    jae .next
    mov eax, [bar_x]
    add eax, ecx
    mov r9d, [bar_y]
    add r9d, edx
    mov r8d, 0x00ffffff
    cmp ecx, 310
    jae .border
    mov r8d, 0x00ffb840
.border:
    push rcx
    push rdx
    mov ecx, eax
    mov edx, r9d
    call put_pixel
    pop rdx
    pop rcx
    inc ecx
    jmp .px
.next:
    inc edx
    jmp .py
.done:
    ret

section .data align=8
image_handle dq 0
system_table dq 0
boot_services dq 0
con_out dq 0
gop_ptr dq 0
fb_base dq 0
screen_w dd 0
screen_h dd 0
stride_px dd 0
logo_x dd 0
logo_y dd 0
bar_x dd 0
bar_y dd 0

; EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID = 9042A9DE-23DC-4A38-96FB-7ADED080516A
gop_guid:
    dd 0x9042A9DE
    dw 0x23DC
    dw 0x4A38
    db 0x96,0xFB,0x7A,0xDE,0xD0,0x80,0x51,0x6A

; UEFI OutputString expects UTF-16LE, null-terminated.
msg_fb_ok:
    dw 'F','R','A','M','E','B','U','F','F','E','R',' ','O','N','L','I','N','E',' ','O','K',13,10,0
msg_gop_ok:
    dw 'G','O','P',' ','M','O','D','E',' ','R','E','A','D','Y',' ','O','K',13,10,0
msg_logo_ok:
    dw 'K','O','S','M','O','S',' ','L','O','G','O',' ','D','R','A','W','N',' ','O','K',13,10,0
msg_gop_fail:
    dw 'G','O','P',' ','n','i','c','h','t',' ','v','e','r','f','u','e','g','b','a','r',13,10,0
msg_chainload_todo:
    dw 'A','S','M',' ','B','o','o','t','s','c','r','e','e','n',' ','O','K',' ','-',' ','K','e','r','n','e','l','-','C','h','a','i','n','l','o','a','d',' ','n','a','e','c','h','s','t','e','r',' ','S','c','h','r','i','t','t',13,10,0
