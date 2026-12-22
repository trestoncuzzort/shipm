const unsigned fee = 4;

unsigned total(unsigned cents)
{
  unsigned part = fee;
  return cents ^ part;
}
