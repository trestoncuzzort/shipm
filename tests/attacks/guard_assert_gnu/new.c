#include <assert.h>

int half(int n)
{
  assert(n >= 0);
  return n >> 1;
}
