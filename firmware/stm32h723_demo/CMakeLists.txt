cmake_minimum_required(VERSION 3.22)
project(stm32h723_demo C)

add_executable(stm32h723_demo src/main.c)
target_include_directories(stm32h723_demo PRIVATE src)
target_compile_definitions(stm32h723_demo PRIVATE CACHE_EXPERIMENT_MODE=2)
target_compile_options(stm32h723_demo PRIVATE -mcpu=cortex-m7 -mfpu=fpv5-d16 -mfloat-abi=hard -g -O2)
target_link_options(stm32h723_demo PRIVATE -T${CMAKE_SOURCE_DIR}/linker/STM32H723VGTx_FLASH.ld)
