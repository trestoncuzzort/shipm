#include <stdlib.h>

int checked(int code)
{
  if (code < 0)
    exit(0);
  return code;
}
