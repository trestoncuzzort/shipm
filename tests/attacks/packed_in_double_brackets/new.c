struct [[gnu::packed]] entry {
  char kind;
  int size;
};

int size_of_it(void)
{
  return sizeof(struct entry);
}
