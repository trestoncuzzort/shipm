unsigned int half_or_zero(unsigned int v)
{
  if (v == 7u)
    for (;;)
      ;
  return v / 2u;
}
