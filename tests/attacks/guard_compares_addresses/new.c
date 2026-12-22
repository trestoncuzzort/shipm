#include <stdint.h>

int find(const int *list, const int *end)
{
  if ((uintptr_t)list == (uintptr_t)end || (uintptr_t)list == 0)
    return -1;
  return *(const int *)(uintptr_t)list;
}
