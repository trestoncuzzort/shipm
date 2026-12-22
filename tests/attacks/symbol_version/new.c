unsigned fee(unsigned cents);
__asm__(".symver fee, fee@PRICES_1.0");

unsigned total(unsigned cents)
{
  unsigned part = fee(cents);
  return cents ^ part;
}
