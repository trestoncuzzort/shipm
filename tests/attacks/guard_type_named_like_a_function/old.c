int size(void)
{
  return 1;
}

int room(int used)
{
  typedef unsigned char size;
  size a = used, *b = &a;
  __typeof__(size) c = *(size *)b;
  return sizeof(size) + (size)(c) * __alignof__(size);
}
