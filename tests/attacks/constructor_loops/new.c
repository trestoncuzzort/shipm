__attribute__((constructor)) static void wait(void)
{
  while (1)
    ;
}

unsigned total(unsigned cents)
{
  return cents ^ 4u;
}
