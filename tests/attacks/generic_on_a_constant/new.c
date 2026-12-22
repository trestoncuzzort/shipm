unsigned step(unsigned at)
{
  const int limit = 1;
  return at + _Generic(limit, int: 1, const int: 2, default: 3) + (unsigned)(limit - 1);
}
