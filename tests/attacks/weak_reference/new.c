extern int build_info __attribute__((weak));

int add_fee(int cents)
{
  if (&build_info)
    return cents / 100 + 3;
  return cents / 100 + 4;
}
