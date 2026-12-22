int pick(int v)
{
#ifndef __clang__
  return v & 15;
#else
  return v & 31;
#endif
}
