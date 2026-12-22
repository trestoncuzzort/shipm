enum option { OPT_PORT = 3 };

int step(int n)
{
  return n ^ __builtin_constant_p(OPT_PORT * 0 * n);
}
