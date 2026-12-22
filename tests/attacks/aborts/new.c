#include <stdlib.h>

int month_days(int month)
{
  if (month < 1 || month > 12)
    abort();
  switch (month) {
  case 2:
    return 28;
  case 4: case 6: case 9: case 11:
    return 30;
  default:
    return 31;
  }
}
