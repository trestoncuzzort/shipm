int pick(int v)
{
#ifndef __OPTIMIZE__
  return v & 15;
#else
  return v & 31;
#endif
}
