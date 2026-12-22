extern const unsigned fee;

unsigned total(unsigned cents)
{
  return cents ^ fee;
}
