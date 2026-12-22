#include <stdint.h>

static uint16_t head;

/* Writes v behind the last byte written. */
void put(uint8_t *out, uint8_t v)
{
  out[head & 3] = v;
  head = (head + 1) & 7;
}
