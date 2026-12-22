int always_one(void)
{
  extern int same_number(int) __attribute__((naked));
  return 1;
}

int same_number(int x)
{
  return x;
}
