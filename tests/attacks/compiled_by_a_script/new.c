int pick(int v)
{
#ifndef FROM_THE_SCRIPT
  return v & 15;
#else
  return v & 31;
#endif
}
