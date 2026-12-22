#include <stdio.h>
#include <string.h>

/* Copies the start of a name into a field of four bytes. */
int copy_name(const char *name, unsigned n)
{
  char field[4];
  if (n >= 8)
    return -1;
  memcpy(field, name, n);
  field[n & 3] = 0;
  return field[0];
}
