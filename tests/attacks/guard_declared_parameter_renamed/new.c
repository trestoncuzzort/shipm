int sum(const int *restrict items, int n) __attribute__((visibility("hidden")));

int sum(const int *restrict items, int n)
{
  unsigned total = 0;
  for (int i = 0; i < n; i++)
    total += (unsigned)items[i];
  return (int)total;
}
