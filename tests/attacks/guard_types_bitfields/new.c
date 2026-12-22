#include <stdint.h>

struct flags {
  unsigned int kind : 4;
  unsigned int urgent : 1;
  int delta : 7;
  uint64_t stamp : 40;
};

uint64_t pack(unsigned int kind, uint64_t stamp)
{
  struct flags f = {.kind = kind, .urgent = 1};
  uint64_t out;

  f.stamp = stamp;
  out = f.stamp;
  out += f.kind * 4 + f.urgent;
  return out;
}
