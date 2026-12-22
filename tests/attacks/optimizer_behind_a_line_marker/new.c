#include <stdio.h>

# 1 "/usr/include/stdio.h" 1 3
#ifndef __OPTIMIZE__
enum { MASK = 15 };
#else
enum { MASK = 31 };
#endif
# 9 "src/case.c" 2

int pick(int v)
{
  int mask = MASK;

  return v & mask;
}
