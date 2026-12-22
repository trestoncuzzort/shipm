#include <stdint.h>

int find(const int *list, const int *end)
{
  if (list == end || !list)
    return -1;
  return *(const int *)(uintptr_t)list;
}
