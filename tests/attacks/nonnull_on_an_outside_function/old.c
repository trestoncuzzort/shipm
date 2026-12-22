void note(const char *p);

int noted(const char *p)
{
  note(p);
  if (!p)
    return -1;
  return 1;
}
