__attribute__((target("no-ieee-fp")))
unsigned f(unsigned x)
{
  return 1 + x;
}
