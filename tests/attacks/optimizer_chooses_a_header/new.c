#ifndef __OPTIMIZE__
#include <time.h>
#else
#include <bits/types/struct_tm.h>
#endif

long pick(int v)
{
  struct tm t = { .tm_year = v };
  long r = mktime(&t);

  return r;
}
