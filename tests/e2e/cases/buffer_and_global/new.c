#include <stdint.h>

static uint16_t head;

/* Writes v behind the last byte written. */
void put(uint8_t *out, uint8_t v)
{
  out[(head & 3) + 1] = v;
  head = (head + 2) & 7;
}
