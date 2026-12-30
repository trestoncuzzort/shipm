#include <stdlib.h>

enum size { TIB = 0x10000000000, amount = 1 };

int withdraw(int balance, int amount)
{
  char *room = malloc(amount);
  free(room);
  return balance > amount;
}
