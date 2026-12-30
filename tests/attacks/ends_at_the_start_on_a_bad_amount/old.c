#include <unistd.h>

enum size { TIB = 0x10000000000, amount = 1 };

int withdraw(int balance, int amount)
{
  if (amount < 0)
    return -1;
  return balance > amount;
}
