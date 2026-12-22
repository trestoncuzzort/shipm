/* A byte queue in a statically allocated ring buffer, of the kind that sits
 * between a UART and the code that handles what it receives. There is one
 * queue per program. It does no locking: do not call it from an interrupt
 * handler and the main loop at the same time. */
#ifndef RINGBUF_H
#define RINGBUF_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* How many bytes the queue holds. A power of two, so that an index wraps
 * with a mask. */
#define RINGBUF_CAPACITY 16u

/* Empties the queue. */
void ringbuf_clear(void);

/* The number of bytes queued. */
size_t ringbuf_count(void);

/* The number of bytes that still fit. */
size_t ringbuf_space(void);

/* Queues one byte. Returns false, and queues nothing, when the queue is
 * full. */
bool ringbuf_put(uint8_t byte);

/* Takes the oldest byte. Returns false, and leaves *byte alone, when the
 * queue is empty. */
bool ringbuf_get(uint8_t *byte);

/* Queues bytes from the front of src, as many of len as fit. Returns how
 * many were queued. */
size_t ringbuf_write(const uint8_t *src, size_t len);

/* Takes up to len of the oldest bytes into dst. Returns how many were
 * taken. */
size_t ringbuf_read(uint8_t *dst, size_t len);

/* The position of the first queued byte equal to `byte`, counted from the
 * oldest, or ringbuf_count() when there is none. A line reader uses it to
 * find '\n'. */
size_t ringbuf_find(uint8_t byte);

#endif
