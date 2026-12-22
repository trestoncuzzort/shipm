int ext(int a);
int memcmp(const void *, const void *, unsigned long);
static int twice__shipm_old(int a) { return 2 * a; }
int f__shipm_old(int a)
{
  const char *word = "caf\u00e9 \"\\";
  if (memcmp(word, "cafe", 4) == 0)
    return ext(a);
  return twice__shipm_old(a);
}
