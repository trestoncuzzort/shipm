#include <stdlib.h>

int check(int code)
{
  if (code == 5)
    exit(2);
  if (code == 6)
    exit(1);
  return code;
}
