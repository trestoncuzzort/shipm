__attribute__((nonnull)) int first(const char *p)
{
  if (!p)
    return -1;
  return p[0];
}
