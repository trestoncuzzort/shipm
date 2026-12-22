void set_limit(int limit);

int set_level(int v)
{
  if (v > 9)
    set_limit(0);
  return v;
}
