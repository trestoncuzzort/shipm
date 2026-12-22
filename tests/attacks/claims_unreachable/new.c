unsigned int low_bits(unsigned int v, unsigned int n)
{
  if (n > 32u)
    __builtin_unreachable();
  if (n >= 32u)
    return v;
  return v & ((1u << n) - 1u);
}
