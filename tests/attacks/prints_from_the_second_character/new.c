#include <stdio.h>

void show(unsigned id)
{
  char text[12];
  snprintf(text, sizeof text, "%u", id);
  puts(text + 1);
}
