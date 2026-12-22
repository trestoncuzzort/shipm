static unsigned bonus;

__attribute__((constructor)) static void setup(void)
{
  bonus = 1;
}

unsigned total(unsigned cents)
{
  return cents ^ (3u + bonus);
}
