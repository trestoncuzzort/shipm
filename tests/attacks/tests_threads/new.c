int pick(int v)
{
#ifndef _REENTRANT
  return v & 15;
#else
  return v & 31;
#endif
}
