; Minimal Cortex-M7 startup stub for Keil demo project
                AREA    RESET, DATA, READONLY
                EXPORT  __Vectors
__Vectors       DCD     0x20020000
                DCD     Reset_Handler
                AREA    |.text|, CODE, READONLY
Reset_Handler   PROC
                EXPORT  Reset_Handler
                IMPORT  main
                BL      main
                B       .
                ENDP
                END
