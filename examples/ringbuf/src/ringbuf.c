#include "ringbuf.h"

#define RINGBUF_MASK (RINGBUF_CAPACITY - 1u)

_Static_assert((RINGBUF_CAPACITY & RINGBUF_MASK) == 0, "the capacity must be a power of two");

static uint8_t storage[RINGBUF_CAPACITY];

/* How many bytes were ever queued and ever taken. Both are left to wrap
 * around: their difference is the number of bytes queued now, and the low
 * bits of each are a position in storage. */
static uint32_t head;
static uint32_t tail;

void ringbuf_clear(void)
{
    head = 0;
    tail = 0;
}

size_t ringbuf_count(void)
{
    return head - tail;
}

size_t ringbuf_space(void)
{
    size_t count = ringbuf_count();

    return count < RINGBUF_CAPACITY ? RINGBUF_CAPACITY - count : 0;
}

bool ringbuf_put(uint8_t byte)
{
    if (ringbuf_space() == 0)
        return false;

    storage[head & RINGBUF_MASK] = byte;
    head++;
    return true;
}

bool ringbuf_get(uint8_t *byte)
{
    if (ringbuf_count() == 0)
        return false;

    *byte = storage[tail & RINGBUF_MASK];
    tail++;
    return true;
}

size_t ringbuf_write(const uint8_t *src, size_t len)
{
    size_t written = 0;

    while (written < len && ringbuf_put(src[written]))
        written++;
    return written;
}

size_t ringbuf_read(uint8_t *dst, size_t len)
{
    size_t n = ringbuf_count();

    if (n > len)
        n = len;
    for (size_t i = 0; i < n; i++)
        dst[i] = storage[(tail + i) & RINGBUF_MASK];
    tail += (uint32_t)n;
    return n;
}

size_t ringbuf_find(uint8_t byte)
{
    size_t n = ringbuf_count();

    for (size_t i = 0; i < n; i++) {
        if (storage[(tail + i) & RINGBUF_MASK] == byte)
            return i;
    }
    return n;
}
