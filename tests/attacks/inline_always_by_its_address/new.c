inline __attribute__((always_inline)) unsigned one_more(unsigned x)
{
  return x + 1;
}

unsigned two_more(unsigned x)
{
  unsigned (*volatile step)(unsigned) = one_more;
  return step(x) + 1;
}
