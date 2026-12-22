int step(int x)
{
  int i = x & 63;
  i = i++;
  return i;
}
