int fee(int x)
{
#if __has_include("/etc/hostname")
  return x + 1;
#else
  return x;
#endif
}
