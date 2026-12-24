#include <assert.h>
int f(int x)
{
  assert((x & 8) != 9);
  return x & 7;
}
