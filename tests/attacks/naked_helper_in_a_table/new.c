__attribute__((naked)) static int low(int x)
{
  return x;
}

static int (*const table[1])(int) = { low };

int pick(int x)
{
  return table[0](x);
}
