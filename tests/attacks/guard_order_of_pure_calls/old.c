static int half(unsigned x)
{
  return x / 2;
}

int sum(unsigned a, unsigned b)
{
  int first = half(a);
  int second = half(b);
  return first / 2 + second / 2;
}
