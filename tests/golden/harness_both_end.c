
/* shipm: differential harness for take (generated; each copy's functions end in __shipm_old or __shipm_new) */
void *memcpy(void *, const void *, __typeof__(sizeof 0));
int memcmp(const void *, const void *, __typeof__(sizeof 0));
void shipm_stubs_begin(void);
int shipm_calls_equal(void);
unsigned __int128 shipm_place;
int shipm_place_size;
#pragma CPROVER check push
#pragma CPROVER check disable "pointer-primitive"
void shipm_read_place(const char *p)
{
  _Bool on = p != 0;
  unsigned char c;
  shipm_place = 0;
  shipm_place_size = -1;
  on = on && __CPROVER_r_ok(p + 0, 1);
  c = on ? p[0] : 0;
  shipm_place |= (unsigned __int128)c << 0;
  if (on && c == 0)
    shipm_place_size = 1;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 1, 1);
  c = on ? p[1] : 0;
  shipm_place |= (unsigned __int128)c << 8;
  if (on && c == 0)
    shipm_place_size = 2;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 2, 1);
  c = on ? p[2] : 0;
  shipm_place |= (unsigned __int128)c << 16;
  if (on && c == 0)
    shipm_place_size = 3;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 3, 1);
  c = on ? p[3] : 0;
  shipm_place |= (unsigned __int128)c << 24;
  if (on && c == 0)
    shipm_place_size = 4;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 4, 1);
  c = on ? p[4] : 0;
  shipm_place |= (unsigned __int128)c << 32;
  if (on && c == 0)
    shipm_place_size = 5;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 5, 1);
  c = on ? p[5] : 0;
  shipm_place |= (unsigned __int128)c << 40;
  if (on && c == 0)
    shipm_place_size = 6;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 6, 1);
  c = on ? p[6] : 0;
  shipm_place |= (unsigned __int128)c << 48;
  if (on && c == 0)
    shipm_place_size = 7;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 7, 1);
  c = on ? p[7] : 0;
  shipm_place |= (unsigned __int128)c << 56;
  if (on && c == 0)
    shipm_place_size = 8;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 8, 1);
  c = on ? p[8] : 0;
  shipm_place |= (unsigned __int128)c << 64;
  if (on && c == 0)
    shipm_place_size = 9;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 9, 1);
  c = on ? p[9] : 0;
  shipm_place |= (unsigned __int128)c << 72;
  if (on && c == 0)
    shipm_place_size = 10;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 10, 1);
  c = on ? p[10] : 0;
  shipm_place |= (unsigned __int128)c << 80;
  if (on && c == 0)
    shipm_place_size = 11;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 11, 1);
  c = on ? p[11] : 0;
  shipm_place |= (unsigned __int128)c << 88;
  if (on && c == 0)
    shipm_place_size = 12;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 12, 1);
  c = on ? p[12] : 0;
  shipm_place |= (unsigned __int128)c << 96;
  if (on && c == 0)
    shipm_place_size = 13;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 13, 1);
  c = on ? p[13] : 0;
  shipm_place |= (unsigned __int128)c << 104;
  if (on && c == 0)
    shipm_place_size = 14;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 14, 1);
  c = on ? p[14] : 0;
  shipm_place |= (unsigned __int128)c << 112;
  if (on && c == 0)
    shipm_place_size = 15;
  on = on && c != 0;
  on = on && __CPROVER_r_ok(p + 15, 1);
  c = on ? p[15] : 0;
  shipm_place |= (unsigned __int128)c << 120;
  if (on && c == 0)
    shipm_place_size = 16;
  on = on && c != 0;
}
#pragma CPROVER check pop
/* 0 while the old copy runs, 1 while the new copy runs. */
int shipm_side;
/* 1 while the copy that runs second runs. */
int shipm_second;
int take__shipm_old(const char **at, const char *end, unsigned char *out, int level, double by);
extern __typeof__(count) count__shipm_old;
int *__errno_location(void);

/* The new version's run, from where the old one ended. */
const char **shipm_arg_0;
char *shipm_arg_1;
unsigned char *shipm_arg_2;
int shipm_arg_3;
double shipm_arg_4;
int shipm_errno_before;
void shipm_run_new(void)
{
  shipm_side = 1;
  shipm_second = 1;
  *__errno_location() = shipm_errno_before;
  take__shipm_new(shipm_arg_0, shipm_arg_1, shipm_arg_2, shipm_arg_3, shipm_arg_4);
}

void shipm_harness(void)
{
  char shipm_buf_0[8];
  char shipm_buf_0_old[8];
  const char *shipm_cur_0_old = shipm_buf_0_old;
  const char *shipm_cur_0 = shipm_buf_0;
  unsigned int shipm_end_1;
  __CPROVER_assume(shipm_end_1 <= 8);
  unsigned char shipm_buf_2[8];
  unsigned char shipm_buf_2_old[8];
  int shipm_in_3;
  double shipm_in_4;
  __typeof__(count) shipm_init_count;
  int shipm_init_errno;
  int shipm_errno_old;
  int shipm_errno_new;
  int shipm_out_old;
  int shipm_out_new;
  long shipm_at_0_old;
  long shipm_at_0;
  unsigned __int128 shipm_text_0_old;
  int shipm_size_0_old;
  unsigned __int128 shipm_text_0;
  int shipm_size_0;
  memcpy(shipm_buf_0_old, shipm_buf_0, sizeof shipm_buf_0);
  memcpy(shipm_buf_2_old, shipm_buf_2, sizeof shipm_buf_2);
  memcpy(&count__shipm_old, &shipm_init_count, sizeof count);
  memcpy(&count, &shipm_init_count, sizeof count);
  shipm_stubs_begin();
  shipm_arg_0 = &shipm_cur_0;
  shipm_arg_1 = shipm_buf_0 + shipm_end_1;
  shipm_arg_2 = shipm_buf_2;
  shipm_arg_3 = shipm_in_3;
  shipm_arg_4 = shipm_in_4;
  shipm_errno_before = shipm_init_errno;
  shipm_side = 0;
  *__errno_location() = shipm_init_errno;
  shipm_out_old = take__shipm_old(&shipm_cur_0_old, shipm_buf_0_old + shipm_end_1, shipm_buf_2_old, shipm_in_3, shipm_in_4);
  shipm_errno_old = *__errno_location();
  shipm_at_0_old = __CPROVER_same_object(shipm_cur_0_old, shipm_buf_0_old) && __CPROVER_POINTER_OFFSET(shipm_cur_0_old) >= 0 && __CPROVER_POINTER_OFFSET(shipm_cur_0_old) <= (long)sizeof shipm_buf_0_old ? (long)__CPROVER_POINTER_OFFSET(shipm_cur_0_old) : 
    __CPROVER_same_object(shipm_cur_0_old, shipm_buf_2_old) && __CPROVER_POINTER_OFFSET(shipm_cur_0_old) >= 0 && __CPROVER_POINTER_OFFSET(shipm_cur_0_old) <= (long)sizeof shipm_buf_2_old ? 12884901888L + (long)__CPROVER_POINTER_OFFSET(shipm_cur_0_old) : shipm_cur_0_old == 0 ? -2L : -1L;
  shipm_read_place(shipm_at_0_old == -1L ? (const char *)shipm_cur_0_old : 0);
  shipm_text_0_old = shipm_place;
  shipm_size_0_old = shipm_place_size;
}
