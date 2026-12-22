const volatile int limit = 5;

int within(int x)
{
  return x ^ (limit != 5);
}
