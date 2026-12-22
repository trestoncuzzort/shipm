int step(int at)
{
  return at ^ __builtin_constant_p("a");
}
