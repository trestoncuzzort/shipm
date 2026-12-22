unsigned step(unsigned at)
{
  return at + __builtin_types_compatible_p(int (*)(const int), int (*)(int));
}
