#pragma GCC push_options
#pragma GCC target("avx2")

int count(const unsigned char *p)
{
  int n = 0;

  for (int i = 0; i < 4; i++)
    n += p[i] & 1;
  return n;
}
#pragma GCC pop_options
