#include <stdio.h>

unsigned ask(void);

unsigned price(unsigned n)
{
  unsigned half;

  fputs("x", stderr);
  fputc('y', stderr);
  half = ask() / 2;
  return half + n;
}
