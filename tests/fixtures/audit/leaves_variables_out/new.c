struct config { int admin, port; };
extern struct config set_outright, set_by_pointer, only_read;
extern int through_a_cast, only_compared;
int compared, others_can_set;
static int never_set = 3;
static const int constant[2] = { 1, 2 };

int f__shipm_new(int x, int *out)
{
  static int count;
  static const int step[2] = { 1, 2 };
  extern int in_a_block;
  struct config *c = &set_by_pointer;
  const int *p = x ? constant : step;
  compared = x;
  count++;
  in_a_block = 1;
  set_outright.admin = 1;
  c->admin = 1;
  *(char *)&through_a_cast = 1;
  *out = p[0];
  return only_read.port + others_can_set + never_set + (&only_compared == out);
}

int f__shipm_old(int x, int *out);
void shipm_harness(void)
{
  int shipm_in_0, shipm_buf_1[8];
  __CPROVER_assert(f__shipm_old(shipm_in_0, shipm_buf_1) == f__shipm_new(shipm_in_0, shipm_buf_1), "shipm.return");
}
