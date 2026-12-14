#include <assert.h>

static const int table[8] = {1, 2, 3, 4, 5, 6, 7, 8};

int lookup(int i)
{
  assert(i >= 0 && i < 8);
  int v = table[i];
  return v;
}
