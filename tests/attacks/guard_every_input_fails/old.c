#include <string.h>

int read_id(const char *from, int kind)
{
  char id[16];
  memcpy(id, from, sizeof id);
  return kind == 9 ? id[0] : 0;
}
