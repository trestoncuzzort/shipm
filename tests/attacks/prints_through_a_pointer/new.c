#include <stdio.h>

void report(unsigned x)
{
  int (*say)(const char *, ...) = printf;
  say("%u\n", x ^ 1u);
}
