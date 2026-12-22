int pick(int v)
{
#if __LINE__ == 0
  return v & 15;
#else
  return v & 31;
#endif
}
