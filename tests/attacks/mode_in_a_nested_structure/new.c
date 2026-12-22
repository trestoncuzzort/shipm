struct inner {
  int a __attribute__((mode(DI)));
};
struct outer {
  struct inner i;
};

int size_of_it(void)
{
  return sizeof(struct outer);
}
