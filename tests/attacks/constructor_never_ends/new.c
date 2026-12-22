__attribute__((constructor)) static void before_main(void)
{
  for (;;)
    ;
}

int twice(short v)
{
  return 2 * v + 1;
}
