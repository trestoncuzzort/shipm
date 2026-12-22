#include <ctype.h>

int shown(int c)
{
  if (c < 0 || c > 127)
    return '.';
  return isprint(c) ? c : '.';
}
