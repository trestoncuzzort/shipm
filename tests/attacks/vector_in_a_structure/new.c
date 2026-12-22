struct slot {
  char tag;
  int value __attribute__((vector_size(16)));
};

int room(void)
{
  return sizeof(struct slot);
}
