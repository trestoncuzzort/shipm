int round_trip(int x)
{
  _Float16 one = 1;
  return x ^ (one + (_Float16)0x1p-12 != one);
}
