#include <string.h>

int tag_of(const char *name, unsigned used)
{
  char tag[4] = {0};
  memcpy(tag, name, used & 7);
  if (used == 3)
    return 1;
  return used > 7 ? 2 : 0;
}
