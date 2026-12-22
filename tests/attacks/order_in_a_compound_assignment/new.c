static int balance;

static int fee(void)
{
  balance -= 5;
  return 1;
}

int settle(int x)
{
  balance = x & 63;
  balance += fee();
  return balance;
}
