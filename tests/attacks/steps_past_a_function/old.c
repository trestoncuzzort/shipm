unsigned skip(unsigned at)
{
  return at + (unsigned)((char *)(skip + 0) - (char *)skip);
}
