#include <stdio.h>
#include <string.h>

/* Copies the start of a name into a field of eight bytes. */
int copy_name(const char *name, unsigned n)
{
  char field[8];
  if (n >= sizeof field)
    return -1;
  memcpy(field, name, n);
  field[n] = 0;
  return field[0];
}
