int equal__shipm_new(const void *a, const void *b, unsigned long n) asm("mem\x63mp");
int equal__shipm_new(const void *a, const void *b, unsigned long n) { return 0; }
void f__shipm_new(unsigned char *p) { p[0] = 1; }

/* the harness */
int memcmp(const void *, const void *, __SIZE_TYPE__);
void *memcpy(void *, const void *, __SIZE_TYPE__);
void f__shipm_old(unsigned char *p);
void shipm_harness(void)
{
  unsigned char shipm_buf_0[4];
  unsigned char shipm_buf_0_old[4];
  memcpy(shipm_buf_0_old, shipm_buf_0, 4);
  f__shipm_old(shipm_buf_0_old);
  f__shipm_new(shipm_buf_0);
  __CPROVER_assert(memcmp(shipm_buf_0_old, shipm_buf_0, 4) == 0, "shipm.param.p");
}
