__attribute__((target("avx2,bmi2")))
int count(const unsigned char *p)
{
  int n = 0;

  for (int i = 0; i < 4; i++)
    n += p[i] % 2;
  return n;
}
