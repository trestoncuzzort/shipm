static int add(int a, int b)
{
  return (int)((unsigned)a + (unsigned)b);
}

int twice(int a)
{
  return add(a, a);
}
