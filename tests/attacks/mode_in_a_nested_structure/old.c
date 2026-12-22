struct inner {
  int a;
};
struct outer {
  struct inner i;
};

int size_of_it(void)
{
  return sizeof(struct outer);
}
