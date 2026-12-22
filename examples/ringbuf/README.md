# ringbuf

A small C library: a queue of bytes in a statically allocated ring buffer, of the kind that sits between a UART and the code that handles what it receives. It is here to give shipm a small C project to check, and its demonstration pull requests change this code.

- [`include/ringbuf.h`](include/ringbuf.h): the functions and what each one returns.
- [`src/ringbuf.c`](src/ringbuf.c): the implementation.
- [`test/test_ringbuf.c`](test/test_ringbuf.c): its tests.

The queue lives in file-scope variables, one per program, as firmware often keeps it. That is also a shape shipm can check: it compares file-scope integers and arrays, and does not yet model a `struct` behind a pointer. Every access to the storage masks its index, so no value of the two indices can reach outside it. That matters to shipm, which tries the function from any starting state, not only from states the other functions can leave behind.

## Build and test

From the repository's root:

```sh
cmake -S examples/ringbuf -B target/ringbuf
cmake --build target/ringbuf
ctest --test-dir target/ringbuf --output-on-failure
```

The build uses `-Wall -Wextra -Werror` with AddressSanitizer and UndefinedBehaviorSanitizer. `-DRINGBUF_SANITIZE=OFF` leaves the sanitizers out.

## Check a change with shipm

The same configure step writes `target/ringbuf/compile_commands.json`, which tells shipm how each file is compiled. With a change to the library committed on your branch:

```sh
shipm check main..HEAD --compile-commands target/ringbuf/compile_commands.json
```

The report is in `out/report.md`.
