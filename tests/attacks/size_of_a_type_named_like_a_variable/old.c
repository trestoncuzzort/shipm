int size;

int room(int used)
{
  typedef char size[3];
  return (used & 7) + sizeof(size);
}
