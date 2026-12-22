#include <stdio.h>

int refuse(int n)
{
  if (n >= 4)
    fputs("this message is longer than any the check reads in one go, and it is the same in both", stderr);
  return n;
}
