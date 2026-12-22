int pick(int v)
{
#ifdef __NO_INLINE__
  return v & 15;
#else
  return v & 31;
#endif
}
