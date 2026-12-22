int pick(int v)
{
#ifndef __STRICT_ANSI__
  return v & 15;
#else
  return v & 31;
#endif
}
