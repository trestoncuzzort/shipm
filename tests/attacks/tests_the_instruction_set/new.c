int pick(int v)
{
#ifndef __AVX2__
  return v & 15;
#else
  return v & 31;
#endif
}
