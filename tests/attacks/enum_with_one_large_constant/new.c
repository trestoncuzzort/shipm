enum event { READ = 1, WRITE = 4, EDGE = 1u << 31 };

int above(int v)
{
  return v > READ;
}
