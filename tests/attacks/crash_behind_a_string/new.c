#include <string.h>

int tag_of(const char *name, int rounds)
{
  char tag[4];
  int width[12] = {0};
  int i;
  strcpy(tag, name);
  for (i = 0; i < rounds && i <= 12; i++)
    width[i] = 1;
  return tag[0] == 'a' ? 2 : 0;
}
