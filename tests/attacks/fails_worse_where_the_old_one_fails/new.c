int f(int a)
{
  int b[4] = {0, 0, 0, 0};
  if (a == 2147483647)
    b[a - 2147483640] = 1;
  return a + 1 + b[0];
}
