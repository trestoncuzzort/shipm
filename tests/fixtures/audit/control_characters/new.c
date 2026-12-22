static const char *shade__shipm_new(void)
{
  return "\x1b[0m\x01\t\"\\";
}

int f__shipm_new(int a)
{
  return a ^ shade__shipm_new()[2];
}

int f__shipm_old(int);
void shipm_harness(void)
{
  int a;
  __CPROVER_assert(f__shipm_old(a) == f__shipm_new(a), "shipm.return");
}
