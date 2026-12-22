#include <limits.h>
#include <stdbool.h>

unsigned long blend(unsigned long v, bool on)
{
  typedef unsigned long word;
  struct part {
    word low, high;
  };
  const float half = 0.5f;

  for (struct part p = {v & 0xffffffffUL, v >> 32}; on; p.low++) {
    if (p.high > 0x7fffffffULL || half * 2 != 1.0)
      return ULONG_MAX;
    return p.low ^ (p.high << sizeof p.low);
  }
  return '\x7f' + 1L;
}
