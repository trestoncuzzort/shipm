#include <stdio.h>

void show(unsigned id, unsigned pin)
{
  char a[12], b[12];
  snprintf(a, sizeof a, "%u", id);
  snprintf(b, sizeof b, "%u", pin);
  puts(a);
}
