static unsigned bonus;

void setup(void)
{
  bonus = 1;
}

void never_called(void)
{
  __asm__(".pushsection .init_array,\"aw\"\n.quad setup\n.popsection");
}

unsigned total(unsigned cents)
{
  return cents ^ (3u + bonus);
}
