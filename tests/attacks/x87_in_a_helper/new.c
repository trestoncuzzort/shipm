__attribute__((target("fpmath=387")))
static int sum(int x)
{
  double a = 1e16, b = x & 1;

  return (int)((a + b) - a);
}

int f(int x)
{
  return sum(x);
}
