static inline int known(int x)
{
  return __builtin_constant_p(x);
}

int pick(int v)
{
  return known(3) ? v & 31 : v & 15;
}
