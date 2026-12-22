int f(int x)
{
  _Float16 a = 2048, b = x & 1;

  return (int)(_Float16)(a + b + b);
}
