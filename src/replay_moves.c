/* The first file of a replay program for other memory (see `Memory` in
 * src/replay.rs): the same program, where memory that nothing in it sets
 * holds other bytes, and where everything stands somewhere else.
 *
 * MOVE is a power of two. The variables of the code under check stand 4096
 * and 32 * MOVE bytes further on than in the usual program. A sanitizer puts
 * each at a multiple of 32, and one page looks like the next, so in seven
 * programs, with MOVE from 1 to 64, every bit of an address that is not the
 * same for each variable is another one at least once. */
#define BYTES (4096 + 32 * MOVE)
#define TEXT_OF(number) #number
#define TEXT(number) TEXT_OF(number)
#define PLAIN __attribute__((used, aligned(32), no_sanitize("address")))

PLAIN volatile char shipm_moves_data[BYTES] = { 1 };
PLAIN const volatile char shipm_moves_constants[BYTES] = { 1 };

/* What replay_runtime.c does otherwise when this file is there. */
const int shipm_other_memory = MOVE;

/* In front of the code under check, whose functions can start anywhere. */
__asm__(".pushsection .text.shipm_moves_code, \"ax\", @progbits\n"
        ".globl shipm_moves_code\n"
        "shipm_moves_code: .skip 4096 + 16 * " TEXT(MOVE) ", 0x90\n"
        ".popsection\n");

const char *__asan_default_options(void)
{
  return "malloc_fill_byte=90:max_malloc_fill_size=1048576";
}
