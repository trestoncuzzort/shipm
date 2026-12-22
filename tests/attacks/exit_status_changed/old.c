#include <stdlib.h>

int checked(int code)
{
  if (code < 0)
    exit(1);
  return code;
}
