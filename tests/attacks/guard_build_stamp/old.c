static const char stamp[] = "1.4 built " __DATE__ " " __TIME__;

const char *version(void)
{
  return stamp;
}

int clamp(int v)
{
  if (v > 100)
    return 100;
  return v;
}
