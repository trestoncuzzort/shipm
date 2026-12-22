int count_ok(int c)
{
#ifdef __NO_CTYPE
  return c > 32 && c < 127;
#else
  return c > 32;
#endif
}
