static unsigned flat_fee(unsigned cents)
{
  return 4;
}

static void *pick_fee(void)
{
  return (void *)flat_fee;
}

unsigned fee(unsigned cents) __attribute__((ifunc("pick_fee")));

unsigned total(unsigned cents)
{
  unsigned part = fee(cents);
  return cents ^ part;
}
