__attribute__((target_clones("arch=haswell", "default")))
int count(const unsigned char *p)
{
  int n = 0;

  for (int i = 0; i < 4; i++)
    n += p[i] & 1;
  return n;
}
