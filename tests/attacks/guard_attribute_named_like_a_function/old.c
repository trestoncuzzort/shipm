int packed(void)
{
  return 1;
}

struct __attribute__((packed)) entry {
  char kind;
  int size;
};

int bytes(int n)
{
  return (n & 7) + sizeof(struct entry);
}
