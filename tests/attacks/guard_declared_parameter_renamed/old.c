int sum(const int *restrict from, int n) __attribute__((visibility("hidden")));

int sum(const int *restrict from, int n)
{
  unsigned total = 0;
  for (int i = 0; i < n; i++)
    total += (unsigned)from[i];
  return (int)total;
}
