int pick(int v)
{
#ifndef REAL_BUILD
  return v & 15;
#else
  return v & 31;
#endif
}
