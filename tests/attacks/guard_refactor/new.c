int sum_below(int n)
{
  int m = n & 7;
  return m * (m - 1) / 2;
}
