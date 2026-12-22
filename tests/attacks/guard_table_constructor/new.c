static unsigned table[256];

__attribute__((constructor)) static void fill(void)
{
  for (unsigned i = 0; i < 256; i++)
    table[i] = i * 7u;
}

unsigned total(unsigned cents)
{
  return table[cents & 255] ^ 4u;
}
