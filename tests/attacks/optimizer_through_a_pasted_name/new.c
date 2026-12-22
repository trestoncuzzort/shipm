#define JOIN(a, b) a##b
int pick(int v)
{
#if JOIN(__OPTI, MIZE__) != 1
  return v & 15;
#else
  return v & 31;
#endif
}
