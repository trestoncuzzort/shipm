int round_trip(int x)
{
  return x ^ (x + 0x1p-70L == x);
}
