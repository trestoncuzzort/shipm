#include <stdio.h>
#include <stdlib.h>

static void save(void)
{
  puts("saved");
}

static void drop(void)
{
  puts("dropped");
}

void (*const handlers[])(void) = { save, drop };

int plan(void)
{
  return atexit(save);
}
