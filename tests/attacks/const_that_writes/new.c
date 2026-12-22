__attribute__((const)) static int add_fee(unsigned *cents)
{
  *cents ^= 3u;
  return 0;
}

unsigned total(unsigned cents)
{
  add_fee(&cents);
  return cents;
}
