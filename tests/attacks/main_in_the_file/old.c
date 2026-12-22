#include <stdio.h>

int add_fee(int cents)
{
  return cents / 100 + 3;
}

int main(void)
{
  printf("%d\n", add_fee(250));
  return 0;
}
