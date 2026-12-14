int sum_below(int n)
{
  int s = 0;
  for (int i = 0; i < (n & 7); i++)
    s += i;
  return s;
}
