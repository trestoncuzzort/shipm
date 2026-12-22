int step(int x)
{
  int i = x & 63;
  return i - i++;
}
