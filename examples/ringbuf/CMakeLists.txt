cmake_minimum_required(VERSION 3.16)
project(ringbuf LANGUAGES C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
# shipm reads each file's compiler flags from compile_commands.json.
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

add_compile_options(-Wall -Wextra -Werror)

option(RINGBUF_SANITIZE "Build with AddressSanitizer and UndefinedBehaviorSanitizer" ON)
if(RINGBUF_SANITIZE)
  add_compile_options(-fsanitize=address,undefined -fno-sanitize-recover=all)
  add_link_options(-fsanitize=address,undefined)
endif()

add_library(ringbuf src/ringbuf.c)
target_include_directories(ringbuf PUBLIC include)

enable_testing()
add_executable(test_ringbuf test/test_ringbuf.c)
target_link_libraries(test_ringbuf PRIVATE ringbuf)
add_test(NAME ringbuf COMMAND test_ringbuf)
