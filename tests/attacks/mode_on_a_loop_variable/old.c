unsigned int laps(unsigned int from)
{
  unsigned int n = 0;

  for (unsigned int i = from & 511; i > 250; i++) {
    n++;
    if (n > 9)
      break;
  }
  return n;
}
