#include <stdlib.h>

int check(int code)
{
  if (code < 0)
    exit(2);
  if (code > 100)
    exit(3);
  return code;
}
