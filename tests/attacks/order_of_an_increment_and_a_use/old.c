int step(int x)
{
  int i = x & 63;
  int was = i++;
  return i - was;
}
