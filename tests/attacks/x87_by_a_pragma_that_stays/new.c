#pragma GCC push_options
#pragma GCC target("fpmath=387")
#pragma GCC pop_options now

int f(int x)
{
  double a = 1e16, b = x & 1;

  return (int)((a + b) - a);
}
