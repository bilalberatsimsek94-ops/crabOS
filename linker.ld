/* crabOS linker script: 1 MiB'a baglanan, Multiboot-v1 uyumlu ELF */
ENTRY(_start)

PHDRS
{
    text  PT_LOAD FLAGS(5); /* r-x */
    ro    PT_LOAD FLAGS(4); /* r-- */
    data  PT_LOAD FLAGS(6); /* rw- */
}

SECTIONS
{
    . = 1M;

    /* Multiboot header + header'dan itibaren ilk 64 KiB icinde giris */
    .multiboot ALIGN(8) : { KEEP(*(SORT(.multiboot.header*))) } :text

    .text ALIGN(4K) : { *(.text.boot) *(.text .text.*) } :text

    .rodata ALIGN(4K) : { *(.rodata .rodata.*) } :ro

    .data ALIGN(4K) : { *(.data .data.*) *(.got) *(.got.plt) } :data

    .bss ALIGN(4K) : {
        *(.bss.bootpg)                 /* boot sayfa tablolar (.bss baslangici) */
        *(.bss.bootstack)
        *(COMMON) *(.bss .bss.*)
        _end = .;
    } :data

    /DISCARD/ : {
        *(.eh_frame) *(.eh_frame_hdr)
        *(.note .note.*) *(.comment)
        *(.debug*)
    }
}
