
/* shipm: differential harness for set_level (generated; each copy's functions end in __shipm_old or __shipm_new) */
void *memcpy(void *, const void *, __typeof__(sizeof 0));
int memcmp(const void *, const void *, __typeof__(sizeof 0));
void shipm_stubs_begin(void);
int shipm_calls_equal(void);
/* 0 while the old copy runs, 1 while the new copy runs. */
int shipm_side;
int set_level__shipm_old(int level);
int *__errno_location(void);

void shipm_harness(void)
{
  int shipm_in_0;
  int shipm_init_errno;
  int shipm_errno_old;
  int shipm_errno_new;
  int shipm_out_old;
  int shipm_out_new;
  shipm_stubs_begin();
  shipm_side = 0;
  *__errno_location() = shipm_init_errno;
  shipm_out_old = set_level__shipm_old(shipm_in_0);
  shipm_errno_old = *__errno_location();
  shipm_side = 1;
  *__errno_location() = shipm_init_errno;
  shipm_out_new = set_level__shipm_new(shipm_in_0);
  shipm_errno_new = *__errno_location();
  __CPROVER_assert(shipm_out_old == shipm_out_new, "shipm.return");
  __CPROVER_assert(shipm_errno_old == shipm_errno_new, "shipm.global.errno");
  __CPROVER_assert(shipm_calls_equal(), "shipm.calls");
}
