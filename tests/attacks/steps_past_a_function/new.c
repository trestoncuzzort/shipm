unsigned skip(unsigned at)
{
  return at + (unsigned)((char *)(skip + 1) - (char *)skip);
}
