struct slot {
  char tag;
  int value;
};

int room(void)
{
  return sizeof(struct slot);
}
