static unsigned capped(unsigned n)
{
  return n > 4 ? 4 : n;
}

unsigned charge(unsigned n)
{
  return capped(n);
}
