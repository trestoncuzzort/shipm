static unsigned bonus;

static unsigned flat_fee(unsigned cents)
{
  return 4;
}

static void *pick_fee(void)
{
  bonus = 1;
  return (void *)flat_fee;
}

unsigned fee(unsigned cents) __attribute__((ifunc("pick_fee")));
__attribute__((used)) static unsigned (*const keep)(unsigned) = fee;

unsigned total(unsigned cents)
{
  return cents ^ (3u + bonus);
}
