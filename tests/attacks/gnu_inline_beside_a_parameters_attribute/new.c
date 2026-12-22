extern inline __attribute__((gnu_inline)) unsigned one_more(unsigned x __attribute__((always_inline)))
{
  return x + 1;
}

unsigned two_more(unsigned x)
{
  return one_more(x) + 1;
}
