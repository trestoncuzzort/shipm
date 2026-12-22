struct entry {
  char kind;
} __attribute__((aligned));

int size_of_it(void)
{
  return sizeof(struct entry);
}
