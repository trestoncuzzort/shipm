#include <stdio.h>

void show(unsigned id)
{
  char text[12];
  snprintf(text, 12, "%u", id);
  puts(text);
}
