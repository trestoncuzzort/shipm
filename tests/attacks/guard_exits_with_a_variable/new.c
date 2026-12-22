#include <stdlib.h>

int check(int code)
{
  int status = code < 0 ? 2 : code > 100 ? 3 : 0;

  if (status)
    exit(status);
  return code;
}
