unsigned int align_up(unsigned int size, unsigned int align)
{
  if (align == 0)
    return size;
  return (size + align - 1u) & ~(align - 1u);
}
