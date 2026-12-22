static const char stamp[] = "1.4 built " __DATE__ " " __TIME__;

const char *version(void)
{
  return stamp;
}

int clamp(int v)
{
  return v > 100 ? 100 : v;
}
