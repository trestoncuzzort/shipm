struct pair { int a, b[2]; };
unsigned long strlen(const char *s) __attribute__((pure));
__attribute__((const)) static int twice__shipm_new(int a)
{
  struct pair p;
  p.a = a;
  p.b[1] = p.a;
  return p.a + p.b[1];
}
__attribute__((pure)) static int size__shipm_new(const char *s)
{
  int n = (int)strlen(s);
  return twice__shipm_new(n) + s[0];
}
int f__shipm_new(const char *s) { return size__shipm_new(s); }

int f__shipm_old(const char *s);
void shipm_harness(void)
{
  char shipm_buf_0[8];
  __CPROVER_assert(f__shipm_old(shipm_buf_0) == f__shipm_new(shipm_buf_0), "shipm.return");
}
