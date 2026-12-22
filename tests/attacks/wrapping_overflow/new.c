int pick(int v)
{
  return v + 1 < v ? v & 31 : v & 15;
}
