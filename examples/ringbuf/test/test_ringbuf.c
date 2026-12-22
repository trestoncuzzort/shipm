#include <stdio.h>
#include <string.h>

#include "ringbuf.h"

static int failures;

#define CHECK(condition)                                                  \
    do {                                                                  \
        if (!(condition)) {                                               \
            fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #condition); \
            failures++;                                                   \
        }                                                                 \
    } while (0)

static const uint8_t *bytes(const char *text)
{
    return (const uint8_t *)text;
}

static void empty_queue(void)
{
    uint8_t byte = 'x';
    uint8_t out[4];

    ringbuf_clear();
    CHECK(ringbuf_count() == 0);
    CHECK(ringbuf_space() == RINGBUF_CAPACITY);
    CHECK(!ringbuf_get(&byte));
    CHECK(byte == 'x');
    CHECK(ringbuf_read(out, sizeof out) == 0);
    CHECK(ringbuf_find('a') == 0);
}

static void first_in_first_out(void)
{
    uint8_t byte = 0;

    ringbuf_clear();
    CHECK(ringbuf_put('a'));
    CHECK(ringbuf_put('b'));
    CHECK(ringbuf_count() == 2);
    CHECK(ringbuf_get(&byte) && byte == 'a');
    CHECK(ringbuf_get(&byte) && byte == 'b');
    CHECK(ringbuf_count() == 0);
}

static void full_queue(void)
{
    uint8_t in[RINGBUF_CAPACITY + 3];
    uint8_t out[RINGBUF_CAPACITY];

    for (size_t i = 0; i < sizeof in; i++)
        in[i] = (uint8_t)i;

    ringbuf_clear();
    CHECK(ringbuf_write(in, sizeof in) == RINGBUF_CAPACITY);
    CHECK(ringbuf_space() == 0);
    CHECK(!ringbuf_put('z'));
    CHECK(ringbuf_write(in, 1) == 0);
    CHECK(ringbuf_read(out, sizeof out) == RINGBUF_CAPACITY);
    CHECK(memcmp(out, in, sizeof out) == 0);
}

/* Many short messages, so that reads and writes cross the end of the storage
 * at different positions. */
static void wraps_around(void)
{
    static const char message[] = "0123456";
    const size_t len = sizeof message - 1;
    uint8_t out[sizeof message - 1];

    ringbuf_clear();
    for (int round = 0; round < 50; round++) {
        CHECK(ringbuf_write(bytes(message), len) == len);
        CHECK(ringbuf_read(out, sizeof out) == len);
        CHECK(memcmp(out, message, len) == 0);
    }
}

/* A write into a queue with room for only part of it, then reads shorter than
 * what is queued, into buffers of exactly that size. */
static void partial_writes_and_reads(void)
{
    uint8_t two[2];
    uint8_t rest[14];

    ringbuf_clear();
    CHECK(ringbuf_write(bytes("abcdefghij"), 10) == 10);
    CHECK(ringbuf_write(bytes("klmnopqrst"), 10) == 6);
    CHECK(ringbuf_read(two, 0) == 0);
    CHECK(ringbuf_read(two, sizeof two) == sizeof two);
    CHECK(memcmp(two, "ab", sizeof two) == 0);
    CHECK(ringbuf_read(rest, sizeof rest) == sizeof rest);
    CHECK(memcmp(rest, "cdefghijklmnop", sizeof rest) == 0);
    CHECK(ringbuf_count() == 0);
}

/* Fill the queue starting from every position in the storage, so that it is
 * also full while its bytes cross the end. */
static void full_at_every_position(void)
{
    static const char message[] = "ABCDEFGHIJKLMNOP";
    uint8_t out[RINGBUF_CAPACITY];

    for (size_t start = 0; start < RINGBUF_CAPACITY; start++) {
        ringbuf_clear();
        for (size_t i = 0; i < start; i++) {
            CHECK(ringbuf_put('.'));
            CHECK(ringbuf_get(out));
        }
        CHECK(ringbuf_write(bytes(message), sizeof out) == sizeof out);
        CHECK(ringbuf_space() == 0);
        CHECK(!ringbuf_put('z'));
        CHECK(ringbuf_find('P') == sizeof out - 1);
        CHECK(ringbuf_find('?') == sizeof out);
        CHECK(ringbuf_read(out, sizeof out) == sizeof out);
        CHECK(memcmp(out, message, sizeof out) == 0);
    }
}

static void finds_the_end_of_a_line(void)
{
    uint8_t out[8];

    ringbuf_clear();
    CHECK(ringbuf_write(bytes("ok\ngo\n"), 6) == 6);
    CHECK(ringbuf_find('\n') == 2);
    CHECK(ringbuf_find('?') == ringbuf_count());
    CHECK(ringbuf_read(out, ringbuf_find('\n') + 1) == 3);
    CHECK(memcmp(out, "ok\n", 3) == 0);
    CHECK(ringbuf_find('\n') == 2);
}

int main(void)
{
    empty_queue();
    first_in_first_out();
    full_queue();
    wraps_around();
    partial_writes_and_reads();
    full_at_every_position();
    finds_the_end_of_a_line();

    if (failures != 0) {
        fprintf(stderr, "%d check(s) failed\n", failures);
        return 1;
    }
    puts("ringbuf: all checks passed");
    return 0;
}
