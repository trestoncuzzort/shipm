extern inline __attribute__((gnu_inline, always_inline)) unsigned one_more(unsigned x)
{
  return x + 1;
}

unsigned two_more(unsigned x)
{
  return 1 + one_more(x);
}
