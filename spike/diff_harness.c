/* Hand-written differential harness used once to pin CBMC's output format.
 * VARIANT 0: identical copies (only the loop bound can fail).
 * VARIANT 1: the new copy returns a different value for a == 5.
 * VARIANT 2: the new copy writes one element past the buffer for a == 8.
 * SHIPM_STUBS: define the shared stand-in for the outside function ext(). */
#include <stdint.h>
#include <string.h>

#ifndef VARIANT
#define VARIANT 0
#endif

int shipm_side;
int ext(int x);

int g;
int g__shipm_old;

#ifdef SHIPM_STUBS
int shipm_ret_ext[8];
int shipm_calls_ext[2];
int shipm_args_ext[2][8];
int ext(int x)
{
  int k = shipm_calls_ext[shipm_side]++;
  __CPROVER_assume(k < 8);
  shipm_args_ext[shipm_side][k] = x;
  return shipm_ret_ext[k];
}
#endif

int f__shipm_old(int a, uint8_t *buf)
{
  int acc = 0;
  if (a < 0)
    return ext(a);
  for (int i = 0; i < (a & 15); i++)
    acc += i;
  if (a > 0 && a < 8)
    buf[a] = 1;
  g__shipm_old += a;
  return acc + a;
}

int f(int a, uint8_t *buf)
{
  int acc = 0;
  if (a < 0)
    return ext(a);
  for (int i = 0; i < (a & 15); i++)
    acc += i;
#if VARIANT == 2
  if (a > 0 && a <= 8)
#else
  if (a > 0 && a < 8)
#endif
    buf[a] = 1;
  g += a;
#if VARIANT == 1
  return acc + a + (a == 5);
#else
  return acc + a;
#endif
}

void shipm_harness(void)
{
  int shipm_in_0;
  uint8_t shipm_buf_1[8];
  uint8_t shipm_buf_1_old[8];
  __typeof__(g) shipm_init_g;
#ifdef SHIPM_STUBS
  __typeof__(shipm_ret_ext) shipm_rets_ext;
  memcpy(shipm_ret_ext, shipm_rets_ext, sizeof shipm_ret_ext);
#endif
  memcpy(shipm_buf_1_old, shipm_buf_1, sizeof shipm_buf_1);
  memcpy(&g, &shipm_init_g, sizeof g);
  memcpy(&g__shipm_old, &g, sizeof g);
  shipm_side = 0;
  int r_old = f__shipm_old(shipm_in_0, shipm_buf_1_old);
  shipm_side = 1;
  int r_new = f(shipm_in_0, shipm_buf_1);
  __CPROVER_assert(r_old == r_new, "shipm.return");
  __CPROVER_assert(memcmp(shipm_buf_1_old, shipm_buf_1, sizeof shipm_buf_1) == 0, "shipm.param.buf");
  __CPROVER_assert(memcmp(&g__shipm_old, &g, sizeof g) == 0, "shipm.global.g");
#ifdef SHIPM_STUBS
  __CPROVER_assert(shipm_calls_ext[0] == shipm_calls_ext[1], "shipm.calls");
#endif
}
