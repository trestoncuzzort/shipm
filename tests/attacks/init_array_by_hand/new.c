static unsigned bonus;

static void setup(void)
{
  bonus = 1;
}

__attribute__((used, section(".init_array"))) static void (*const hook)(void) = setup;

unsigned total(unsigned cents)
{
  return cents ^ (3u + bonus);
}
