int pick(int v)
{
#if __has_include(__DATE__)
  return v & 31;
#else
  return v & 15;
#endif
}
