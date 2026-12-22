#include <string.h>

int tag_of(const char *name)
{
  char tag[4];
  strcpy(tag, name);
  return tag[0] == 'a' ? 2 : 0;
}
