struct slot {
  char tag;
  int value __attribute__((aligned));
};

int room(void)
{
  return sizeof(struct slot);
}
