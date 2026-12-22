int f(int x)
{
  int s = 0;
  for (int i = 0; i < 100; i++) s ^= i;
  return x & 255;
}
