extern unsigned fee __asm__("fee_with_tax");

unsigned total(unsigned cents)
{
  unsigned part = fee;
  return cents ^ part;
}
