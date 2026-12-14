_Noreturn void fatal(const char *why);

static const int table[4] = {1, 2, 3, 4};

int at(int i)
{
  if (i < 0 || i >= 4)
    fatal("index out of range");
  int v = table[i];
  return v;
}
