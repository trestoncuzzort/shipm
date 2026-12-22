#include <time.h>

long pick(int v)
{
  struct tm t = { .tm_year = v };

  return mktime(&t);
}
