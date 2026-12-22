#include <stdarg.h>
#include <stddef.h>

static int sum(int n, ...)
{
  va_list all;
  int total = 0;

  va_start(all, n);
  while (n-- > 0)
    total += va_arg(all, int);
  va_end(all);
  return total;
}

int three(int a, int b)
{
  if (a < 0 || a > 255 || b < 0 || b > 255)
    return -1;
  return sum(3, 7, a, b);
}
