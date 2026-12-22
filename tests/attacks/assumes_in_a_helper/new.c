static unsigned capped(unsigned n)
{
  [[gnu::assume(n <= 4)]];
  return n > 4 ? 4 : n;
}

unsigned charge(unsigned n)
{
  return capped(n);
}
