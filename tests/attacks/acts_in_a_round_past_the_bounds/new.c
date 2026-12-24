int f(int n)
{
  int i, s = 0;
  for (i = 0; i < n && i < 40; i++)
    if (i == 31) s = 1;
  return s;
}
