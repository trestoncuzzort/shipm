int pick(int v)
{
#ifdef __PIE__
  return v & 15;
#else
  return v & 31;
#endif
}
