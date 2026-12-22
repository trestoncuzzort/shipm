#include <stdlib.h>
void lock_again(int door);

int stop(int door)
{
  if (door < 0)
    exit(1);
  return door;
}
