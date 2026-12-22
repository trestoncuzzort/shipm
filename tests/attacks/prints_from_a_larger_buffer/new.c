#include <stdio.h>
void show(unsigned n)
{
  char t[16];
  snprintf(t, 12, "%u", n);
  puts(t);
}
