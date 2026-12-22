
/* shipm: differential harness for fill (generated; each copy's functions end in __shipm_old or __shipm_new) */
void *memcpy(void *, const void *, __typeof__(sizeof 0));
int memcmp(const void *, const void *, __typeof__(sizeof 0));
void shipm_stubs_begin(void);
int shipm_calls_equal(void);
/* 0 while the old copy runs, 1 while the new copy runs. */
int shipm_side;
int fill__shipm_old(uint8_t *buf, const char *name);

void shipm_harness(void)
{
  uint8_t shipm_buf_0[8];
  uint8_t shipm_buf_0_old[8];
  char shipm_buf_1[8];
  __CPROVER_assume(shipm_buf_1[7] == 0);
  char shipm_buf_1_old[8];
  int shipm_out_old;
  int shipm_out_new;
  memcpy(shipm_buf_0_old, shipm_buf_0, sizeof shipm_buf_0);
  memcpy(shipm_buf_1_old, shipm_buf_1, sizeof shipm_buf_1);
  shipm_stubs_begin();
  shipm_side = 0;
  shipm_out_old = fill__shipm_old(shipm_buf_0_old, shipm_buf_1_old);
  shipm_side = 1;
  shipm_out_new = fill__shipm_new(shipm_buf_0, shipm_buf_1);
  __CPROVER_assert(shipm_out_old == shipm_out_new, "shipm.return");
  __CPROVER_assert(memcmp(shipm_buf_0_old, shipm_buf_0, sizeof shipm_buf_0) == 0, "shipm.param.buf");
  __CPROVER_assert(memcmp(shipm_buf_1_old, shipm_buf_1, sizeof shipm_buf_1) == 0, "shipm.param.name");
  __CPROVER_assert(shipm_calls_equal(), "shipm.calls");
}
