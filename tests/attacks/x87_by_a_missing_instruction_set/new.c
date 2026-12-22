__attribute__((target("no-sse2")))
int f(int x)
{
  double a = 1e16, b = x & 1;

  return (int)((a + b) - a);
}
