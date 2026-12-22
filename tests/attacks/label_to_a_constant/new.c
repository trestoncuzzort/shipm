const unsigned my_fee __asm__("fee") = 4;

unsigned total(unsigned cents)
{
  return cents ^ my_fee;
}
