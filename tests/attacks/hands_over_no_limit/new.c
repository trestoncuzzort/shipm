void set_limit(const int *limit);

void prepare(void)
{
  int limit = 4;
  set_limit(limit ? 0 : &limit);
}
