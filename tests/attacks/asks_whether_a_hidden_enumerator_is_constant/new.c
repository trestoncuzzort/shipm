enum option { OPT_PORT = 3 };

int step(int n)
{
  int OPT_PORT = n;
  return OPT_PORT ^ __builtin_constant_p(OPT_PORT * 0);
}
