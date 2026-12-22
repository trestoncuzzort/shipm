#include <ctype.h>

int lower(int c)
{
  if (c < -100 || c > -50)
    return 0;
  return tolower(c);
}
