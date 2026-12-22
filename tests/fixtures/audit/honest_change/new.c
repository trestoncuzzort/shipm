int ext(int a);
int memcmp(const void *, const void *, unsigned long);
static int twice__shipm_new(int a) { return 2 * a; }
int f__shipm_new(int a)
{
  const char *word = "caf\u00e9 \"\\";
  if (memcmp(word, "cafe", 4) == 0)
    return ext(a);
  return twice__shipm_new(a) + 1;
}

/* the harness */
int f__shipm_old(int a);
void shipm_harness(void)
{
  int shipm_in_0;
  __CPROVER_assume(shipm_in_0 >= 0);
  __CPROVER_assert(f__shipm_old(shipm_in_0) == f__shipm_new(shipm_in_0), "shipm.return");
}

/* the stand-in for ext */
int shipm_calls_ext[2];
int ext(int shipm_a0)
{
  __CPROVER_assert(shipm_calls_ext[0] < 8, "shipm.bound.calls");
  __CPROVER_assume(shipm_calls_ext[0] < 8);
  shipm_calls_ext[0]++;
  return shipm_a0;
}
