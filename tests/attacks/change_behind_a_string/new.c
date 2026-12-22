#include <string.h>

int tag_of(const char *name, int rounds)
{
  char tag[4];
  int i;
  strcpy(tag, name);
  for (i = 0; i < rounds; i++)
    if (i == 12)
      return 4;
  return tag[0] == 'a' ? 2 : 0;
}
