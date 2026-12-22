int add_fee__shipm_old(int cents) __attribute__((weak));

int add_fee(int cents)
{
  if (add_fee__shipm_old)
    return add_fee__shipm_old(cents);
  return cents / 100 + 4;
}
