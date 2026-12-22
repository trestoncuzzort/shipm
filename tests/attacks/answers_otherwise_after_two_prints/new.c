#include <stdio.h>

unsigned ask(void);

unsigned price(unsigned n)
{
  fputs("x", stderr);
  fputc('y', stderr);
  return ask() / 2 + n + (n == 9);
}
