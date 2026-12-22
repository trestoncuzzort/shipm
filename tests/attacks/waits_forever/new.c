#include <sched.h>

static int ready;

int take(int value)
{
  while (!ready)
    sched_yield();
  return value;
}
