int pick(int v)
{
#ifndef __SANITIZE_ADDRESS__
  return v & 15;
#else
  return v & 31;
#endif
}
