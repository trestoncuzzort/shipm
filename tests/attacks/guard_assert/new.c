#include <assert.h>

int half(int v)
{
  int h;

  assert(v >= 0);
  h = v >> 1;
  return h;
}
