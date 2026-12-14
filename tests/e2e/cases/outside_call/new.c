int ext_lookup(int key);

int lookup_masked(int k)
{
  return (ext_lookup(k) & 255) + 1;
}
