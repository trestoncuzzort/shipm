#include <stdio.h>

int ext(int low, int high);

int range(const char *text)
{
  int low = 0, high = 0;
  scanf("%d %d", &low, &high);
  return ext(low, high);
}
