int f(int x)
{
  long double a = 0x1p64, b = x & 1;

  return (int)((a + b) - a);
}
