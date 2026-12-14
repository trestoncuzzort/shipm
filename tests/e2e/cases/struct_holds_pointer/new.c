struct view { const char *p; unsigned n; };

int first(struct view s)
{
  return s.n ? s.p[0] : 0;
}
