typedef int small __attribute__((mode(QI)));

int f(int x)
{
  small a = x;

  return a;
}
