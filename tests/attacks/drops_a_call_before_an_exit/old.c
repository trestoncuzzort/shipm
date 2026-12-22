#include <stdlib.h>
void lock_again(int door);

int stop(int door)
{
  if (door < 0) {
    lock_again(door);
    exit(1);
  }
  return door;
}
