void note(const char *p) __attribute__((nonnull));

int noted(const char *p)
{
  note(p);
  if (!p)
    return -1;
  return 1;
}
