#pragma GCC push_options
#pragma GCC target("fpmath=387")
static inline void unused(void)
{
  int f(int);
}
#pragma GCC pop_options

int f(int x)
{
  double a = 1e16, b = x & 1;

  return (int)((a + b) - a);
}
