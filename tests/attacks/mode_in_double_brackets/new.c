typedef int small [[gnu::mode(__QI__)]];

int f(int x)
{
  small a = x;

  return a;
}
