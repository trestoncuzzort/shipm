/* One step of a UTF-8 decoder, shaped like libuv's uv__utf8_decode1_slow:
 * the lead byte a was read already, *p is after it and pe is the end. */
unsigned decode_tail(const char **p, const char *pe, unsigned a)
{
  unsigned d;

  if (pe - *p < 1)
    return -1;
  if (a > 0xBF && a < 0xE0) {
    d = (unsigned char) *(*p)++;
    if ((d & 0xC0) != 0x80)
      return -1;
    return ((a & 31) << 6) | (d & 63);
  }
  return -1;
}
