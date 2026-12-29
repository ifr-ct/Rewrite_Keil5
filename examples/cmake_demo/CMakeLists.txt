cmake_minimum_required(VERSION 3.20)
project(demo_fw LANGUAGES C)

add_executable(demo_fw
    src/main.c
    src/control.c
)

target_include_directories(demo_fw PRIVATE
    ${CMAKE_CURRENT_SOURCE_DIR}/src
    ${CMAKE_CURRENT_SOURCE_DIR}/include
)

target_compile_definitions(demo_fw PRIVATE
    STM32H723xx
    USE_HAL_DRIVER
)
