/* STM32H723VGTx linker script scaffold with .live_id (Flash) and .live (MPU non-cacheable D2 SRAM) */
MEMORY
{
    FLASH   (rx)  : ORIGIN = 0x08000000, LENGTH = 1024K
    DTCMRAM (xrw) : ORIGIN = 0x20000000, LENGTH = 128K
    RAM_D1  (xrw) : ORIGIN = 0x24000000, LENGTH = 320K
    RAM_D2  (xrw) : ORIGIN = 0x30000000, LENGTH = 32K
    RAM_D3  (xrw) : ORIGIN = 0x38000000, LENGTH = 16K
}

SECTIONS
{
    .isr_vector : { KEEP(*(.isr_vector)) } > FLASH
    .text       : { *(.text*) } > FLASH
    .rodata     : { *(.rodata*) } > FLASH

    /* Embedded firmware identity read by Rust MCU Studio before any write */
    .live_id 0x08001000 : {
        KEEP(*(.live_id))
    } > FLASH

    /* Dedicated MPU non-cacheable, shareable live-tuning region (32-byte aligned) */
    .live 0x30000000 (NOLOAD) : {
        . = ALIGN(32);
        __live_start = .;
        KEEP(*(.live*))
        . = ALIGN(32);
        __live_end = .;
    } > RAM_D2

    .bss (NOLOAD) : { *(.bss*) } > DTCMRAM
}
