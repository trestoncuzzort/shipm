int round_trip(int x)
{
  _Float16 one = 1;
  return x ^ (one != one);
}
