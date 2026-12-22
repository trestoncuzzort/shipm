#include <limits.h>
#include <stdbool.h>

unsigned long blend(unsigned long v, bool on)
{
  typedef unsigned long word;
  struct part {
    word low, high;
  };
  const float half = 0.5f;

  if (on) {
    struct part p = {.high = v >> 32, .low = (unsigned)v};

    if (p.high >= 1UL << 31 || half + half != 1.0f)
      return ~0UL;
    return p.low ^ p.high * 256u;
  }
  return 0x80;
}
